//! paginas.cpp (3ª parte): Mesa e Dock, Telas, Protetor, Spotlight, Imagem de Fundo, Notificações, Som, Foco, Tela
//! Bloqueada, Privacidade, Senha, Usuários, Contas, Jogos, iCloud, Teclado, Mouse, Trackpad, Impressoras, Experimental
//! e a lista da barra lateral.
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::ffi::c_void;
use std::rc::Rc;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;
use comum::atalhos_proprios as ap;

use crate::modelo::*;
use crate::paginas::*;
use crate::paginas2::*;
use crate::sistema as sys;
use crate::{bitmap_from_file, button_face, menu, open_uri, popup_badge, push, rebuild, set_setting, setting, text, window};

fn num_setting(k: &str, def: f32) -> f32 {
    let v = setting(k, "");
    if v.is_empty() {
        def
    } else {
        v.trim().parse().unwrap_or(def)
    }
}
fn set_num(k: &'static str) -> impl Fn(f32) {
    move |v| set_setting(k, &(v.round() as i32).to_string())
}
fn flag(label: &str, k: &'static str, def: &'static str, detail: &str) -> Row {
    toggle(label, move || setting(k, def) != "0", move |on| set_setting(k, if on { "1" } else { "0" }), detail)
}
fn flag1(label: &str, k: &'static str, def: &'static str) -> Row {
    toggle(label, move || setting(k, def) == "1", move |on| set_setting(k, if on { "1" } else { "0" }), "")
}
fn def(mut r: Row, d: f32) -> Row {
    r.has_def = true;
    r.def = d;
    r
}
fn icones_dock_dir() -> String {
    sys::known_folder(&FOLDERID_RoamingAppData).map(|p| format!("{p}\\Shell\\icones-dock")).unwrap_or_default()
}
fn reg_sz(key: &str, name: &str) -> String {
    let mut b = [0u16; 260];
    let mut cb = 520u32;
    let (k, n) = (wz(key), wz(name));
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, pc(&k), pc(&n), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as *mut c_void), Some(&mut cb));
    }
    from_w(&b)
}
fn reg_set_sz(key: &str, name: &str, v: &str) {
    let (k, n, d) = (wz(key), wz(name), wz(v));
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, pc(&k), pc(&n), REG_SZ.0, Some(d.as_ptr() as *const c_void), (d.len() * 2) as u32);
    }
}
fn file_stem(f: &str) -> String {
    std::path::Path::new(f).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

// ================= Personalizar o Dock / a Mesa (pedido de 20/11/2026, na linha do MyDockFinder)
pub fn personalizar_dock() -> Page {
    let mut p = Page::default();
    let tahoe = setting("liquid_glass", "0") == "1";
    let esp = def(slider("Espaço entre os ícones", 0.0, 32.0, || num_setting("dock_espaco", 0.0), set_num("dock_espaco"), "Juntos", "Separados"), 0.0);
    let marg = def(slider("Distância da borda da tela", 0.0, 40.0, || num_setting("dock_margem", 5.0), set_num("dock_margem"), "Encostado", "Longe"), 5.0);
    // no Mac a janela maximizada encosta no Dock; quem quiser um respiro entre os dois escolhe aqui (issue #8)
    let folga = def(slider("Espaço acima das janelas maximizadas", 0.0, 24.0, || num_setting("dock_folga", 0.0), set_num("dock_folga"), "Encostado", "Longe"), 0.0);
    p.groups.push(g(vec![esp, marg, folga], "Tamanho e Espaço", ""));
    let (raio_def, opac_def) = if tahoe { (61.0, 39.0) } else { (43.0, 45.0) };
    let raio = def(slider("Arredondamento dos cantos", 0.0, 100.0, move || num_setting("dock_raio", raio_def), set_num("dock_raio"), "Reto", "Pílula"), raio_def);
    const CORES: [&str; 4] = ["auto", "clara", "escura", "destaque"];
    let cor = popup("Cor do vidro", &["Automática", "Clara", "Escura", "Cor de destaque"], || {
        let v = setting("dock_cor", "auto");
        CORES.iter().position(|c| *c == v).unwrap_or(0) as i32
    }, |i| set_setting("dock_cor", CORES[i.clamp(0, 3) as usize]));
    let opac = def(slider("Opacidade do vidro", 0.0, 100.0, move || num_setting("dock_opacidade", opac_def), set_num("dock_opacidade"), "Transparente", "Sólido"), opac_def);
    p.groups.push(g(vec![raio, cor, opac], "Fundo", ""));
    let ind = popup("Indicador de app aberto", &["Ponto", "Traço"], || (setting("dock_indicador", "ponto") == "traco") as i32, |i| set_setting("dock_indicador", if i == 1 { "traco" } else { "ponto" }));
    // issue #40: ícones do Launchpad menores (a grade continua a mesma)
    let lp = popup("Tamanho dos ícones do Launchpad", &["Grande", "Médio", "Pequeno"], || {
        let v: f64 = setting("launchpad_icones", "1").trim().parse().unwrap_or(1.0);
        if v < 0.78 {
            2
        } else if v < 0.93 {
            1
        } else {
            0
        }
    }, |i| set_setting("launchpad_icones", match i {
        2 => "0.7",
        1 => "0.85",
        _ => "1",
    }));
    p.groups.push(g(vec![
        flag("Mostrar o Finder", "dock_finder", "1", "Desligado, o Finder só aparece no Dock com uma janela aberta."),
        flag("Mostrar o Launchpad", "dock_launchpad", "1", ""),
        lp,
        // pedido no Discord (IggY): pastas no Launchpad, como no Mac; desligado, nada muda
        flag("Pastas no Launchpad", "launchpad_pastas", "0", "Segure um ícone do Launchpad e arraste-o sobre outro para criar uma pasta."),
        estilo_launchpad(),
        flag("Mostrar a divisória", "dock_separador", "1", ""),
        flag("Separar os apps abertos que não estão no Dock", "dock_separar_abertos", "1", ""),
        flag("Pôr os ícones fora do formato num quadrado cinza (Tahoe e Golden Gate)", "dock_icones_cinza", "1", ""),
        flag("Mostrar o nome ao passar o ponteiro", "dock_rotulos", "1", ""),
        ind,
        // issue #444: o ponto do Mac é pequeno demais para alguns
        popup("Tamanho do indicador", &["Normal", "Grande"], || (setting("dock_indicador_tamanho", "normal") == "grande") as i32, |i| set_setting("dock_indicador_tamanho", if i == 1 { "grande" } else { "normal" })),
        flag("Pular quando chega uma notificação", "pulo_notificacao", "1", ""),
        // opt-in: curva de ampliação suave (smoothstep com espaçamento pela integral exata) e saltos que terminam no chão
        flag("Física do Dock como no Mac", "dock_fisica", "0", "Ampliação mais suave e saltos que sempre terminam no chão."),
        // opt-in: mola interrompível na ampliação e no ocultar automático, rolagem com inércia na galeria de widgets
        flag("Animações com mola", "animacao_molas", "0", "A ampliação e o ocultar automático seguem uma mola que pode ser interrompida; a rolagem da galeria de widgets desliza com inércia."),
        popup_v(
            &tr_pick("Motor do efeito Gênio", "Genie animation engine"),
            vec![
                tr_pick("Compositor (padrão)", "Compositor (default)"),
                tr_pick("GPU 4x MSAA + Sombra", "GPU 4x MSAA + Shadow"),
                tr_pick("Clássico (DWM)", "Classic (DWM)"),
            ],
            || match setting("genio_motor", "composicao").as_str() {
                "gpu" => 1,
                "antigo" => 2,
                _ => 0,
            },
            |i| set_setting("genio_motor", ["composicao", "gpu", "antigo"][i.clamp(0, 2) as usize]),
        ),
        flag("Pular como no Mac", "dock_pulo_mac", "0", "O app que pede atenção pula 60 segundos e depois 3 segundos a cada minuto, até você abri-lo."),
        flag("Ampliação com a curva do Mac", "dock_curva_mac", "0", "Usa o alcance e a curva da ampliação do Dock do macOS 27."),
    ], "Itens e Animações", ""));
    let online_nota = tr_pick(
        "Desligado por padrão. Quando ligado, Alterar Ícone… busca o catálogo do GitHub sob demanda.",
        "Off by default. When enabled, Change Icon… searches the GitHub catalog on demand.",
    );
    let url_atual = setting(comum::icones_online::KEY_CATALOG_URL, "");
    let url_rot = if url_atual.trim().is_empty() {
        tr_pick("Padrão (GitHub)", "Default (GitHub)")
    } else {
        url_atual.clone()
    };
    let mi_key = comum::siri::le_chave(comum::icones_online::MACOSICONS_KEY_SLOT);
    let mi_rot = if mi_key.trim().is_empty() {
        tr_pick("Nenhuma (chave grátis de 50/mês)", "None (50/mo free key)")
    } else {
        comum::siri::chave_mascarada(mi_key.trim())
    };
    p.groups.push(g(vec![
        button("Ícones próprios", "Abrir a Pasta…", || {
            let d = icones_dock_dir();
            if d.is_empty() {
                return;
            }
            let _ = std::fs::create_dir_all(&d);
            shell_open(&d, None);
        }, "Ponha um PNG com o nome do .exe (chrome.png, discord.png) ou do app (Google Chrome.png) nesta pasta para trocar o ícone dele no Dock. Imagens de 512 × 512 com a margem do Mac ficam melhores."),
        toggle(
            &tr_pick("Catálogo online de ícones do macOS", "Online macOS icons catalog"),
            || setting(comum::icones_online::KEY_ONLINE, "0") == "1",
            |on| set_setting(comum::icones_online::KEY_ONLINE, if on { "1" } else { "0" }),
            &online_nota,
        ),
        button(
            &tr_pick("URL do catálogo", "Catalog URL"),
            &tr_pick("Alterar…", "Change…"),
            move || {
                let atual = setting(comum::icones_online::KEY_CATALOG_URL, "");
                let pre = if atual.trim().is_empty() {
                    comum::icones_online::DEFAULT_CATALOG_URL.to_string()
                } else {
                    atual
                };
                crate::ask_text(
                    &tr_pick("URL do catálogo", "Catalog URL"),
                    &tr_pick(
                        "Link HTTPS do index.json. Deixe vazio para voltar ao catálogo padrão do GitHub.",
                        "HTTPS URL for index.json. Leave blank to reset to the default GitHub catalog.",
                    ),
                    &tr("Salvar"),
                    false,
                    Rc::new(|t: String| {
                        let t = t.trim();
                        if t.is_empty() || t == comum::icones_online::DEFAULT_CATALOG_URL {
                            set_setting(comum::icones_online::KEY_CATALOG_URL, "");
                        } else if comum::icones_online::parse_https_url(t).is_some() {
                            set_setting(comum::icones_online::KEY_CATALOG_URL, t);
                        }
                        comum::icones_online::clear_cache();
                        rebuild();
                    }),
                    &pre,
                );
            },
            &url_rot,
        ),
        button(
            &tr_pick("Chave da API macOSicons.com (opcional)", "macOSicons.com API key (optional)"),
            &tr_pick("Definir…", "Set Key…"),
            move || {
                crate::ask_text(
                    &tr_pick("Chave da API macOSicons.com", "macOSicons.com API Key"),
                    &tr_pick(
                        "Opcional: cole sua chave grátis (50 pedidos/mês) do macosicons.com. Fica cifrada com DPAPI neste PC. Deixe vazio para remover.",
                        "Optional: paste your free 50/mo key from macosicons.com. Stored DPAPI-encrypted on this PC. Leave blank to remove.",
                    ),
                    &tr("Salvar"),
                    true,
                    Rc::new(|t: String| {
                        comum::icones_online::save_macosicons_key(t.trim());
                        rebuild();
                    }),
                    "",
                );
            },
            &mi_rot,
        ),
        button(
            &tr_pick("Cache de ícones", "Icon cache"),
            &tr_pick("Limpar Cache", "Clear Cache"),
            || {
                comum::icones_online::clear_cache();
                rebuild();
            },
            "",
        ),
    ], "Ícones", ""));
    p.groups.push(plain(buttons(vec![("Restaurar o Padrão", f0(|| {
        for k in ["dock_espaco", "dock_margem", "dock_folga", "dock_raio", "dock_opacidade"] {
            set_setting(k, "");
        }
        set_setting("dock_cor", "auto");
        set_setting("dock_indicador", "ponto");
        for k in ["dock_launchpad", "dock_separador", "dock_separar_abertos", "dock_rotulos"] {
            set_setting(k, "1");
        }
        rebuild();
    }))])));
    p
}
pub fn personalizar_palco() -> Page {
    let mut p = Page::default();
    p.groups.push(g(vec![
        flag(&tr_pick("Mostrar apps recentes", "Show Recent Applications"), "palco_recentes", "1", &tr_pick("Desligado: a faixa oculta automaticamente e desliza ao encostar na borda da tela.", "Off: auto-hides the strip and slides it in when your pointer hits the screen edge.")),
        flag(&tr_pick("Mostrar itens na Mesa", "Show Desktop Items"), "palco_mesa_icones", "1", &tr_pick("Desligado: oculta os ícones da mesa enquanto o Organizador Visual está ativo (reaparecem ao clicar no papel de parede).", "Off: hides desktop icons while Stage Manager is active (they reappear when clicking the wallpaper).")),
    ], &tr_pick("Faixa e Área de Trabalho", "Strip & Desktop"), ""));
    p.groups.push(g(vec![
        popup_v(&tr_pick("Mostrar janelas de um aplicativo", "Show windows from an application"), vec![tr_pick("Todas de Uma Vez", "All at Once"), tr_pick("Uma de Cada Vez", "One at a Time")], || if setting("palco_janelas", "todas") == "uma" { 1 } else { 0 }, |i| set_setting("palco_janelas", if i == 1 { "uma" } else { "todas" })),
        popup_v(&tr_pick("Visual e animações", "Visuals & animations"), vec![tr_pick("macOS 3D e voo (GPU)", "macOS 3D & Fly (GPU)"), tr_pick("Clássico 2D (DWM)", "Classic 2D (DWM)")], || if setting("palco_visual", "classico") == "classico" { 1 } else { 0 }, |i| set_setting("palco_visual", if i == 1 { "classico" } else { "macos" })),
        note(&tr_pick("Arraste um cartão para o palco (ou use Shift+Clique) para agrupar apps; clique com o botão direito num cartão para separar grupos.", "Drag a card onto the stage (or Shift+Click) to group apps; right-click any card to split groups.")),
    ], &tr_pick("Janelas e Visual", "Windows & Visuals"), ""));
    p
}
pub fn personalizar_mesa() -> Page {
    let mut p = Page::default();
    let tam = def(slider("Tamanho dos ícones", 16.0, 128.0, || num_setting("mesa_icone_tamanho", 64.0), set_num("mesa_icone_tamanho"), "Pequeno", "Grande"), 64.0);
    let esp = def(slider("Espaço da grade", -20.0, 80.0, || num_setting("mesa_espaco", 0.0), set_num("mesa_espaco"), "Junto", "Separado"), 0.0);
    let txt = def(slider("Tamanho do texto", 10.0, 16.0, || num_setting("mesa_texto", 12.0), set_num("mesa_texto"), "10", "16"), 12.0);
    p.groups.push(g(vec![
        flag("Mostrar ícones na mesa", "mesa_icones", "1", ""),
        tam,
        esp,
        txt,
        flag1("Alinhar à grade", "mesa_grade", "0"),
        toggle("Usar Pilhas", || setting("mesa_pilhas", "0") == "1", |on| set_setting("mesa_pilhas", if on { "1" } else { "0" }), "Agrupa os arquivos da mesa por tipo."),
        flag("Nome escuro em papel de parede claro", "mesa_nome_escuro", "1", "Desligado, o nome fica sempre branco com sombra, como no Mac."),
    ], "Ícones da Mesa", ""));
    // GitHub #10: como no Finder do Mac (Ajustes > Geral > Mostrar estes itens na mesa)
    p.groups.push(g(vec![
        flag("Discos rígidos", "mesa_discos_internos", "0", ""),
        flag("Discos externos", "mesa_discos_externos", "0", "Pendrives, cartões de memória, HDs externos, CDs e DVDs."),
    ], "Mostrar estes itens na mesa", ""));
    p.groups.push(g(vec![
        flag("Tempo", "widget.tempo.on", "1", ""),
        flag("Relógio", "widget.relogio.on", "1", ""),
        flag("Calendário", "widget.calendario.on", "1", ""),
        flag("Relógio Mundial", "widget.mundial.on", "1", ""),
        flag("Nascer do Sol", "widget.sol.on", "1", ""),
        flag("Relógio Digital", "widget.digital.on", "0", ""), // novo: desligado por padrão
        flag("Fase da Lua", "widget.lua.on", "0", ""), // GitLab #17: desligados por padrão
        flag("Notas", "widget.notas.on", "0", ""),
        flag("Lembretes", "widget.lembretes.on", "0", ""),
        flag("Tocando Agora", "widget.musica.on", "0", ""),
    ], "Widgets na Mesa", ""));
    p.groups.push(plain(buttons(vec![("Restaurar o Padrão", f0(|| {
        for k in ["mesa_icone_tamanho", "mesa_espaco", "mesa_texto"] {
            set_setting(k, "");
        }
        rebuild();
    }))])));
    p
}

// ================= Mesa e Dock
unsafe extern "system" fn mon_cb(hm: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
    let v = &mut *(lp.0 as *mut Vec<(String, String)>);
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !GetMonitorInfoW(hm, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() || mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0 {
        return TRUE;
    }
    let dev = from_w(&mi.szDevice);
    let mut name = dev.strip_prefix("\\\\.\\").unwrap_or(&dev).to_string(); // \\.\DISPLAY2 -> DISPLAY2
    let mut dd = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
    if EnumDisplayDevicesW(PCWSTR(mi.szDevice.as_ptr()), 0, &mut dd, 0).as_bool() && dd.DeviceString[0] != 0 {
        name += &format!(" ({})", from_w(&dd.DeviceString));
    }
    v.push((dev, name));
    TRUE
}
pub fn mesa_dock() -> Page {
    let mut p = Page::default();
    let numf = |k: &str, d: &str| setting(k, d).trim().parse::<f32>().unwrap_or(0.0);
    let size = def(slider("Tamanho", 16.0, 128.0, move || numf("tamanho", "48"), set_num("tamanho"), "Pequeno", "Grande"), 48.0);
    let mag = flag1("Ampliação", "ampliacao", "0");
    let mut mag_size = def(slider("Tamanho da ampliação", 16.0, 256.0, move || numf("ampliacao_tamanho", "128"), set_num("ampliacao_tamanho"), "Pequeno", "Grande"), 128.0);
    mag_size.enabled = setting("ampliacao", "0") == "1";
    // dock_posicao = baixo | esquerda | direita
    let pos = popup("Posição na tela", &["Esquerda", "Embaixo", "Direita"], || match setting("dock_posicao", "baixo").as_str() {
        "esquerda" => 0,
        "direita" => 2,
        _ => 1,
    }, |i| set_setting("dock_posicao", match i {
        0 => "esquerda",
        2 => "direita",
        _ => "baixo",
    }));
    // Monitor do Dock (dock_monitor = nome do monitor, ex. \\.\DISPLAY2; vazio = o principal)
    // PR #355: "todos" = um Dock em cada monitor
    let mut mons: Vec<(String, String)> = vec![(String::new(), "Tela principal".into()), ("todos".into(), "Todos os monitores".into())];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(mon_cb), LPARAM(&mut mons as *mut _ as isize));
    }
    let devs: Vec<String> = mons.iter().map(|m| m.0.clone()).collect();
    let (d1, d2) = (devs.clone(), devs.clone());
    let mut mon_row = popup_v("Monitor do Dock", mons.iter().map(|m| m.1.clone()).collect(), move || {
        let v = setting("dock_monitor", "");
        d1.iter().position(|d| d.eq_ignore_ascii_case(&v)).unwrap_or(0) as i32
    }, move |i| set_setting("dock_monitor", &d2[(i.max(0) as usize).min(d2.len() - 1)]));
    mon_row.enabled = devs.len() > 2;
    let mut fosco_todos = flag("Vidro fosco no Dock em todas as telas", "dock_fosco_todos", "0", "Com o Dock em vários monitores, usa o mesmo vidro fosco em todos sem mudar os menus e painéis.");
    fosco_todos.enabled = devs.len() > 2;
    // GitHub #14: a barra de tarefas do Windows nos monitores secundários (o Dock fica só no principal)
    let mut barra_win = flag("Manter a barra de tarefas do Windows nos outros monitores", "barra_windows_secundaria", "0", "O Dock fica só na tela principal.");
    barra_win.enabled = devs.len() > 2;
    // Inteligente: só esconde quando uma janela encosta no Dock (pedido de um usuário no Reddit)
    // issue #179 (PR #187): o Dock desligado (ocultar=desligado) sai de vez (para usar outro, como o MyDockFinder), sem
    // reservar espaço. Agora é o botão "Dock" no topo, como o da Ilha Dinâmica; o modo de ocultar de antes fica guardado
    let dock_on = setting("ocultar", "0") != "desligado";
    let dock = toggle("Dock", || setting("ocultar", "0") != "desligado", |v| {
        if v {
            let antes = setting("ocultar_antes_desligar", "0");
            set_setting("ocultar", if antes == "desligado" { "0" } else { &antes });
        } else {
            set_setting("ocultar_antes_desligar", &setting("ocultar", "0"));
            set_setting("ocultar", "desligado");
        }
        rebuild();
    }, "Desligado, o Dock não aparece e não reserva espaço na tela (para usar outro, como o MyDockFinder).");
    let hide = popup("Ocultar o Dock", &["Nunca", "Automaticamente", "Quando uma janela encostar nele"], || match setting("ocultar", "0").as_str() {
        "1" => 1,
        "inteligente" => 2,
        _ => 0,
    }, |i| set_setting("ocultar", match i {
        1 => "1",
        2 => "inteligente",
        _ => "0",
    }));
    // barrinha na borda onde o Dock oculto fica (sugestão do Discord)
    let mut barra = flag1("Mostrar barra quando o Dock estiver oculto", "dock_barra_oculto", "1");
    barra.enabled = matches!(setting("ocultar", "0").as_str(), "1" | "inteligente");
    // issue #8: a janela minimizada vai para o ícone do app
    let min_icon = flag1("Minimizar janelas no ícone do aplicativo", "dock_minimizar_no_icone", "0");
    // pedido: fechar o app com o botão do meio do rato, desligado por padrão
    let meio_fecha = flag("Fechar o app com o botão do meio", "dock_meio_fecha", "0", "Desligado, o botão do meio abre uma janela nova do app.");
    // issue #607: clicar no ícone do app que já está na frente oculta as janelas dele (ligado por padrão, como era)
    let clique_oculta = flag("Ocultar o app ao clicar no ícone dele", "dock_clique_oculta", "1", "Só vale para o app que já está na frente. Desligado, o clique não faz nada, como no Mac.");
    // pedido: travar os ícones do Dock (desligado por padrão); ligado, nenhum ícone sai do lugar nem do Dock ao ser arrastado
    let travar = flag("Travar os ícones do Dock", "dock_travar_icones", "0", "Ligado, os ícones não podem ser arrastados para mudar de lugar nem para fora do Dock.");
    // Discord (Mahdi): "Minimizar janelas usando" do Mac: o gênio ou a escala (a janela encolhe sem deformar)
    let mut min_efeito = popup("Minimizar janelas usando", &["Efeito gênio", "Efeito escala"], || if setting("minimizar_efeito", "genio") == "escala" { 1 } else { 0 }, |i| set_setting("minimizar_efeito", if i == 1 { "escala" } else { "genio" }));
    min_efeito.enabled = setting("genio", "1") == "1";
    // jogos minimizam e voltam na hora por padrão: no Alt+Tab de um jogo em tela cheia a animação só atrasava
    let mut min_jogos = flag1("Animar jogos ao minimizar", "genio_jogos", "0");
    min_jogos.enabled = setting("genio", "1") == "1";
    // como o macOS: o que o duplo clique na barra de título faz (titulo_duplo; o padrão é o zoom de sempre)
    let titulo_duplo = popup("Clicar duas vezes na barra de título de uma janela para", &["Preencher", "Zoom", "Minimizar", "Não Fazer Nada"], || match setting("titulo_duplo", "zoom").as_str() {
        "preencher" => 0,
        "minimizar" => 2,
        "nada" => 3,
        _ => 1,
    }, |i| set_setting("titulo_duplo", ["preencher", "zoom", "minimizar", "nada"][i.min(3) as usize]));
    // Discord (Mahdi): a duração do gênio/escala e de abrir, fechar e ampliar janelas (em %: 100 = normal, 200 = o dobro)
    let velocidade = velocidade_animacoes();
    let anim = flag1("Animar aplicativos ao abrir", "animar_abertura", "1");
    let ind = flag1("Mostrar indicadores de aplicativos abertos", "indicadores", "1");
    let dl = flag1("Mostrar a pasta Downloads no Dock", "dock_downloads", "1");
    // Discord (vanerd): um botão no Dock que minimiza tudo e mostra a mesa (de novo, devolve as janelas)
    let mesa_btn = flag1("Mostrar o botão Mostrar Mesa no Dock", "dock_mostrar_mesa", "0");
    let previa = flag1("Mostrar a prévia das janelas ao parar o ponteiro", "dock_previa", "0"); // issue #467
    // issue #548: a prévia era grande demais e demorava para abrir: tamanho e espera ajustáveis
    let previa_tam = popup("Tamanho da prévia", &["Pequeno", "Médio", "Grande"], || match setting("dock_previa_tamanho", "m").as_str() {
        "p" => 0,
        "g" => 2,
        _ => 1,
    }, |i| set_setting("dock_previa_tamanho", ["p", "m", "g"][i.min(2) as usize]));
    let previa_atraso = popup("Abrir a prévia", &["Na hora", "Depois de um instante", "Devagar"], || match setting("dock_previa_atraso", "250").as_str() {
        "80" => 0,
        "600" => 2,
        _ => 1,
    }, |i| set_setting("dock_previa_atraso", ["80", "250", "600"][i.min(2) as usize]));
    // issue #452: as janelas voltam para dentro ao soltar por cima da barra de menus ou do Dock (como no Mac)
    let limites = flag1("Manter as janelas entre a barra de menus e o Dock", "limitar_janelas", "1");
    // o Dock do Mac também faz isto com arquivos (issue #659)
    let mola = flag("Trazer o app ao segurar um arquivo em cima", "dock_mola", "0", "As janelas do app aparecem, para soltar o arquivo numa delas.");
    let pers = link_subpagina("Personalizar o Dock…", "Personalizar o Dock", personalizar_dock, 0, 0);
    let mut linhas = vec![dock];
    if dock_on {
        linhas.extend([size, mag, mag_size, pos, mon_row, fosco_todos, barra_win, hide, barra, min_efeito, min_jogos, titulo_duplo, min_icon, meio_fecha, clique_oculta, travar, anim, velocidade, ind, previa, previa_tam, previa_atraso, limites, dl, mesa_btn, mola, pers]);
    }
    p.groups.push(g(linhas, "Dock", ""));
    for (dev, name) in mons.iter().skip(2) {
        let mut rows = Vec::new();
        for (label, key) in [("Dock neste monitor", "dock_omit"), ("Barra de menus neste monitor", "barra_omit")] {
            let read = dev.clone();
            let write = dev.clone();
            rows.push(toggle(label, move || !setting(key, "").split('|').any(|d| d.eq_ignore_ascii_case(&read)), move |on| {
                let old = setting(key, "");
                let mut devs: Vec<&str> = old.split('|').filter(|d| !d.is_empty() && !d.eq_ignore_ascii_case(&write)).collect();
                if !on {
                    devs.push(&write);
                }
                set_setting(key, &devs.join("|"));
            }, ""));
        }
        p.groups.push(g(rows, name, "Estas opções filtram “Todos os monitores”. A barra de tarefas do Windows tem prioridade sobre o Dock."));
    }
    // como no macOS 15/26 (Mesa e Dock > Área de Trabalho e Organizador Visual)
    let icons = toggle("Mostrar ícones na mesa", || setting("mesa_icones", "1") != "0", |v| set_setting("mesa_icones", if v { "1" } else { "0" }), "");
    let pers_mesa = link_subpagina("Personalizar a Mesa…", "Personalizar a Mesa", personalizar_mesa, 0, 0);
    let mut anim_espacos = toggle(
        &tr_pick("Animar transições entre áreas de trabalho", "Animate workspace transitions"),
        || setting("animar_espacos", "1") != "0",
        |v| set_setting("animar_espacos", if v { "1" } else { "0" }),
        &tr_pick(
            "Desliza janelas ao alternar áreas de trabalho, revela o novo papel de parede em círculo e anima a entrada dos widgets.",
            "Slides windows when switching workspaces, reveals the new wallpaper in a circle, and animates widgets entering.",
        ),
    );
    anim_espacos.enabled = setting("reduzir_movimento", "0") != "1";
    p.groups.push(g(vec![icons, pers_mesa, anim_espacos, popup("Clicar no papel de parede para mostrar a mesa", &["Sempre", "Só no Organizador Visual", "Nunca"], || match setting("clique_mostra_mesa", "palco").as_str() {
        "1" => 0,
        "0" => 2,
        _ => 1,
    }, |i| set_setting("clique_mostra_mesa", match i {
        0 => "1",
        2 => "0",
        _ => "palco",
    }))], "Área de Trabalho", ""));
    // Discord: cantos arredondados nos monitores de canto reto (cantos_tela, cantos_tela_raio)
    let cantos_on = setting("cantos_tela", "0") == "1";
    let cantos = toggle("Cantos arredondados na tela", || setting("cantos_tela", "0") == "1", |on| {
        set_setting("cantos_tela", if on { "1" } else { "0" });
        rebuild();
    }, "Arredonda os cantos de cada monitor, como nas telas do Mac.");
    let mut cantos_raio = def(slider("Raio dos cantos", 1.0, 100.0, || num_setting("cantos_tela_raio", 12.0), set_num("cantos_tela_raio"), "Pequeno", "Grande"), 12.0);
    cantos_raio.enabled = cantos_on;
    // no controle é difícil acertar o número: dá para digitar
    let raio = || num_setting("cantos_tela_raio", 12.0).round();
    let mut cantos_exato = link_v("Valor exato", move || {
        crate::ask_text(&tr("Raio dos cantos em pt (de 1 a 100)"), "", "OK", false, Rc::new(|v: String| {
            if let Some(pt) = le_raio(&v) {
                set_setting("cantos_tela_raio", &pt.to_string());
                rebuild();
            }
        }), &raio().to_string());
    }, 0, 0, move || format!("{} pt", raio()));
    cantos_exato.enabled = cantos_on;
    p.groups.push(g(vec![cantos, cantos_raio, cantos_exato], "Cantos da Tela", ""));
    let spi_arranging = |on: bool| unsafe {
        let _ = SystemParametersInfoW(SYSTEM_PARAMETERS_INFO_ACTION(0x0083), on as u32, None, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    };
    p.groups.push(g(vec![
        toggle("Arrastar janelas para as bordas da tela para organizar", sys::snap_enabled, move |on| {
            sys::set_snap_enabled(on);
            if on && setting("encaixe_windows", "0") == "1" {
                spi_arranging(true);
            }
        }, ""),
        // o Snap do Windows no lugar do nosso (PR #14)
        toggle("Usar o encaixe do Windows (Snap)", || setting("encaixe_windows", "0") == "1", move |v| {
            set_setting("encaixe_windows", if v { "1" } else { "0" });
            if v && sys::snap_enabled() {
                spi_arranging(true);
            } else if !v && find_window("ShellMensagens").is_some() {
                spi_arranging(false);
            }
        }, ""),
        flag1("Manter os cantos arredondados ao maximizar", comum::ampliacao::CANTOS_AO_MAXIMIZAR, "0"),
        // issue #4: como no Mac, o Finder fica no Alt+Tab mesmo sem janela
        flag("Mostrar o Finder no Alt+Tab mesmo sem janelas", "seletor_finder", "0", ""),
        uri("Navegador padrão", "ms-settings:defaultapps", 0, 0),
    ], "Janelas", ""));
    // Organizador Visual (Stage Manager)
    p.groups.push(g(vec![
        flag1("Organizador Visual", "organizador", "0"),
        link_subpagina(&tr_pick("Personalizar Organizador Visual…", "Customize Stage Manager…"), &tr_pick("Organizador Visual", "Stage Manager"), personalizar_palco, 0, 0),
    ], "Organizador Visual", "Os outros apps ficam numa faixa lateral; clique ou arraste uma miniatura para trazer ou agrupar apps."));
    // Cantos Ativos (como no Mac): uma ação por canto da tela; o Shell lê canto_se/sd/ie/id
    const VALS: [&str; 12] = ["nada", "mission", "janelas", "mesa", "launchpad", "notificacoes", "central", "spotlight", "bloquear", "tela", "nota", "estante"];
    const NAMES: [&str; 12] = ["Nada", "Mission Control", "Janelas do Aplicativo", "Mesa", "Launchpad", "Central de Notificações", "Central de Controle", "Spotlight", "Bloquear Tela", "Descansar a Tela", "Nota Rápida", "Estante"];
    let corner = |label: &str, k: &'static str, d: &'static str| popup(label, &NAMES, move || {
        let v = setting(k, d);
        VALS.iter().position(|x| *x == v).unwrap_or(0) as i32
    }, move |i| set_setting(k, VALS[i.clamp(0, 11) as usize]));
    p.groups.push(g(vec![
        corner("Canto superior esquerdo", "canto_se", "nada"),
        corner("Canto superior direito", "canto_sd", "nada"),
        corner("Canto inferior esquerdo", "canto_ie", "nada"),
        corner("Canto inferior direito", "canto_id", "nada"), // issue #439
        note("Leve o ponteiro até um canto da tela para fazer a ação. Não funciona arrastando nem com um app em tela cheia."),
    ], "Cantos Ativos", ""));
    // a Estante na borda (shell/src/prateleira.rs): desligada por padrão; a lista é a mesma da Estante da Ilha
    p.groups.push(g(vec![
        flag1("Estante na borda da tela", "estante_borda", "0"),
        note("Uma aba fina na borda direita da tela principal. Solte arquivos nela para guardar; clique para ver a Estante (Ctrl+V cola, Enter abre, Del tira). Também abre pelo Canto Ativo e pelo atalho Estante."),
    ], "Estante", ""));
    p
}

// ================= Telas
static ALL_RES: Global<bool> = Global::new(false);
/// PR #457: a tela escolhida (sys::Display::device); vazio = a principal
static TELA: Global<String> = Global::new(String::new());
/// as telas do cabeçalho lado a lado, na ordem da mesa (da esquerda para a direita), como no macOS: cada uma com a
/// proporção dela, todas da mesma altura, encolhendo juntas se não couberem. Devolve os retângulos na ordem de ds
fn telas_caixas(ds: &[sys::Display], rr: RectF) -> Vec<RectF> {
    const GAP: f32 = 28.0;
    const MAXW: f32 = 220.0;
    let mut h = 78.0f32;
    let mut w: Vec<f32> = ds
        .iter()
        .map(|d| {
            let (dw, dh) = ((d.rc.right - d.rc.left) as f32, (d.rc.bottom - d.rc.top) as f32);
            MAXW.min(h * if dh > 0.0 { dw / dh } else { 1.6 })
        })
        .collect();
    let mut total = GAP * (ds.len() as f32 - 1.0) + w.iter().sum::<f32>();
    let avail = (rr.right - rr.left) - 40.0;
    if total > avail && total > 0.0 {
        let k = avail / total;
        h *= k;
        w.iter_mut().for_each(|x| *x *= k);
        total = GAP * (ds.len() as f32 - 1.0) + w.iter().sum::<f32>();
    }
    let mut ord: Vec<usize> = (0..ds.len()).collect();
    ord.sort_by_key(|&i| ds[i].rc.left); // estável
    let mut r = vec![rf(0.0, 0.0, 0.0, 0.0); ds.len()];
    let (mut x, top) = ((rr.left + rr.right) / 2.0 - total / 2.0, rr.top + 14.0 + (78.0 - h));
    for i in ord {
        r[i] = rf(x, top, x + w[i], top + h);
        x += w[i] + GAP;
    }
    r
}
pub unsafe fn draw_cover(c: &Ctx, b: &ID2D1Bitmap, area: RectF, rad: f32) {
    let s2 = b.GetSize();
    let k = ((area.right - area.left) / s2.width).max((area.bottom - area.top) / s2.height);
    let (w_, h) = (s2.width * k, s2.height * k);
    let (cx, cy) = ((area.left + area.right) / 2.0, (area.top + area.bottom) / 2.0);
    let pushed = if rad > 0.0 {
        push_round(c, area, rad)
    } else {
        c.rt.PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        false
    };
    c.rt.DrawBitmap(b, Some(&rf(cx - w_ / 2.0, cy - h / 2.0, cx + w_ / 2.0, cy + h / 2.0)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
    if pushed {
        c.rt.PopLayer();
    } else if rad <= 0.0 {
        c.rt.PopAxisAlignedClip();
    }
}
pub fn telas() -> Page {
    let mut p = Page::default();
    // PR #457: antes só a tela principal aparecia (EnumDisplayDevices + PRIMARY_DEVICE) e resolução e taxa eram sempre as dela
    let mut ds = sys::displays();
    let sel = ds.iter().rposition(|d| d.device == *TELA.get()).unwrap_or(0);
    if ds.is_empty() {
        ds.push(sys::Display { device: String::new(), name: String::new(), rc: RECT { left: 0, top: 0, right: 1920, bottom: 1080 }, primary: true });
    }
    *TELA.get() = ds[sel].device.clone();
    let dev = ds[sel].device.clone(); // copiado para os fechamentos
    let devp = Some(dev.as_str());
    let sel_primary = ds[sel].primary;
    for d in ds.iter_mut() {
        if d.name.is_empty() {
            d.name = "Tela".into(); // text() traduz
        }
    }
    let mode = sys::current_resolution(devp);
    let wall = sys::wallpaper_rapido();
    // monitor com a imagem de fundo na tela e o pé, como no macOS 26; nome embaixo; com mais de uma tela, a escolhida
    // tem o contorno na cor de destaque e um clique escolhe outra
    let many = ds.len() > 1;
    let ds2 = ds.clone();
    let mut head = custom(150.0, move |c, rr| unsafe {
        let boxes = telas_caixas(&ds, rr);
        for (i, d) in ds.iter().enumerate() {
            let scr = boxes[i];
            let cx = (scr.left + scr.right) / 2.0;
            fill_rr(c, scr, 5.0, col(0.08, 0.08, 0.09, 1.0));
            let inn = inflate(scr, -3.0);
            if let Some(b) = bitmap_from_file(&wall, 480) {
                draw_cover(c, &b, inn, 0.0);
            } else {
                c.br.SetColor(&c.accent);
                c.rt.FillRectangle(&inn, &c.br);
            }
            if many && i == sel {
                stroke_rr(c, inflate(scr, 3.0), 7.0, c.accent, 2.5);
            }
            fill_rr(c, rf(cx - 22.0, scr.bottom, cx + 22.0, scr.bottom + 6.0), 1.5, col(0.55, 0.55, 0.57, 1.0)); // pé
            let nr = if many { rf(scr.left - 12.0, scr.bottom + 14.0, scr.right + 12.0, scr.bottom + 34.0) } else { rf(rr.left, scr.bottom + 14.0, rr.right, scr.bottom + 34.0) };
            text(c, &d.name, nr, &c.center, if !many || i == sel { c.text } else { c.text2 });
        }
        c.br.SetColor(&if c.dark { col(1.0, 1.0, 1.0, 0.1) } else { col(0.0, 0.0, 0.0, 0.08) });
        c.rt.FillRectangle(&rf(rr.left - 20.0, rr.bottom - 1.0, rr.right + 20.0, rr.bottom), &c.br);
    });
    if many {
        head = on_click_at(head, move |pt, rr| {
            let boxes = telas_caixas(&ds2, rr);
            // a tela ou o nome embaixo dela
            if let Some(i) = boxes.iter().position(|b| pt.x >= b.left - 12.0 && pt.x <= b.right + 12.0 && pt.y >= b.top - 4.0 && pt.y <= b.bottom + 34.0) {
                if *TELA.get() != ds2[i].device {
                    *TELA.get() = ds2[i].device.clone();
                    rebuild();
                }
            }
        });
    }
    p.groups.push(plain(head));
    // resoluções numa lista dentro da caixa (a atual destacada); "Mostrar todas" abre as de outras proporções
    let all = *ALL_RES.get();
    let cur_ar = if mode.h > 0 { mode.w as f32 / mode.h as f32 } else { 0.0 };
    let mut shown: Vec<sys::Mode> = Vec::new();
    for m in sys::resolutions(devp) {
        if shown.contains(&m) {
            continue;
        }
        if !all && m.h > 0 && (m.w as f32 / m.h as f32 - cur_ar).abs() > 0.02 {
            continue;
        }
        shown.push(m);
    }
    shown.sort_by(|a, b| (b.w * b.h).cmp(&(a.w * a.h)));
    if !all && shown.len() > 6 {
        // as 6 em volta da atual
        let ci = shown.iter().position(|m| *m == mode).unwrap_or(0) as i32;
        let from = (ci - 2).clamp(0, shown.len() as i32 - 6) as usize;
        shown = shown[from..from + 6].to_vec();
    }
    let mut rg = g0(vec![]);
    if !shown.is_empty() {
        let (s1, s2) = (shown.clone(), shown.clone());
        let dev = dev.clone();
        let list = custom(8.0 + shown.len() as f32 * 34.0, move |c, rr| unsafe {
            for (k, m) in s1.iter().enumerate() {
                let r = rf(rr.left + 8.0, rr.top + 4.0 + k as f32 * 34.0, rr.right - 8.0, rr.top + 4.0 + (k + 1) as f32 * 34.0);
                let cur = *m == mode;
                if cur {
                    fill_rr(c, r, 6.0, if c.dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.08) });
                } else if k > 0 && s1[k - 1] != mode {
                    c.br.SetColor(&c.line);
                    c.rt.FillRectangle(&rf(r.left + 10.0, r.top - 0.5, r.right - 10.0, r.top + 0.5), &c.br);
                }
                text(c, &format!("{} × {}", m.w, m.h), rf(r.left + 10.0, r.top, r.right - 10.0, r.bottom), &c.body, c.text);
            }
        });
        rg.rows.push(on_click_at(list, move |p, rr| {
            let k = ((p.y - rr.top - 4.0) / 34.0) as i32;
            if k >= 0 && (k as usize) < s2.len() {
                sys::set_resolution(s2[k as usize], Some(&dev));
                rebuild();
            }
        }));
    }
    rg.rows.push(toggle("Mostrar todas as resoluções", || *ALL_RES.get(), |on| {
        *ALL_RES.get() = on;
        rebuild();
    }, ""));
    p.groups.push(rg);
    // o brilho (DDC/CI) só fala com a tela principal
    if sel_primary && sys::brightness() >= 0.0 {
        // brilho_mac (pedido do Discord, desligado por padrão): o aviso de brilho do Mac nas teclas de brilho, como o de
        // volume; com a Ilha mostrando o volume, o brilho continua indo para ela
        p.groups.push(g0(vec![
            slider("Brilho", 0.0, 1.0, || sys::brightness().max(0.0), sys::set_brightness, &g1(0xE706), &g1(0xE706)),
            toggle("Mostrar o aviso de brilho do Mac", || setting("brilho_mac", "0") == "1", |on| set_setting("brilho_mac", if on { "1" } else { "0" }), "Aparece ao mudar o brilho pelas teclas, como o aviso de volume. Com a Ilha Dinâmica mostrando o volume, o brilho aparece nela."),
        ]));
    }
    let rates = sys::refresh_rates(devp);
    if rates.len() > 1 {
        let cr = sys::refresh_rate(devp);
        let ci = rates.iter().position(|r| *r == cr).unwrap_or(0) as i32;
        let ol: Vec<String> = rates.iter().map(|r| format!("{r} Hertz")).collect();
        p.groups.push(g0(vec![popup_v("Taxa de atualização", ol, move || ci, move |k| {
            sys::set_refresh_rate(rates[k as usize], Some(&dev));
        })]));
    }
    // escala, rotação, HDR e Night Shift (antes só no Configurações do Windows): w_tela.rs, da tela escolhida no cabeçalho
    p.groups.extend(crate::w_tela::linhas_da_tela(&TELA.get().clone()));
    p
}

// ================= Protetor de Tela
const SAVER_FILES: [&str; 7] = ["", "scrnsave.scr", "Bubbles.scr", "Ribbons.scr", "Mystify.scr", "PhotoScreensaver.scr", "ssText3d.scr"];
const SAVER_NAMES: [&str; 7] = ["Nenhum", "Em Branco", "Bolhas", "Fitas", "Mistificar", "Fotos", "Texto 3D"];
fn spi(a: SYSTEM_PARAMETERS_INFO_ACTION, ui: u32) {
    unsafe {
        let _ = SystemParametersInfoW(a, ui, None, SPIF_UPDATEINIFILE | SPIF_SENDWININICHANGE);
    }
}
pub fn protetor() -> Page {
    let mut p = Page::default();
    p.groups.push(g0(vec![
        popup("Protetor de tela", &SAVER_NAMES, || {
            let f = reg_sz("Control Panel\\Desktop", "SCRNSAVE.EXE");
            let f = std::path::Path::new(&f).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            (1..7).find(|&i| f.eq_ignore_ascii_case(SAVER_FILES[i])).unwrap_or(0) as i32
        }, |i| unsafe {
            if i == 0 {
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, w!("Control Panel\\Desktop"), w!("SCRNSAVE.EXE"));
                spi(SPI_SETSCREENSAVEACTIVE, 0);
                return;
            }
            let s = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into());
            reg_set_sz("Control Panel\\Desktop", "SCRNSAVE.EXE", &format!("{s}\\System32\\{}", SAVER_FILES[i as usize]));
            spi(SPI_SETSCREENSAVEACTIVE, 1);
        }),
        popup_v("Iniciar o protetor de tela quando inativo", minute_labels("Após "), || unsafe {
            let (mut s, mut on) = (0u32, BOOL(0));
            let _ = SystemParametersInfoW(SPI_GETSCREENSAVETIMEOUT, 0, Some(&mut s as *mut u32 as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            let _ = SystemParametersInfoW(SPI_GETSCREENSAVEACTIVE, 0, Some(&mut on as *mut BOOL as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            minute_index(if on.as_bool() { (s / 60) as i32 } else { 0 })
        }, |i| {
            let m = MINUTES[i as usize];
            if m != 0 {
                spi(SPI_SETSCREENSAVETIMEOUT, (m * 60) as u32);
            } else {
                spi(SPI_SETSCREENSAVEACTIVE, 0);
            }
        }),
    ]));
    p.groups.push(plain(buttons(vec![("Pré-visualizar", f0(|| {
        let f = reg_sz("Control Panel\\Desktop", "SCRNSAVE.EXE");
        if !f.is_empty() {
            shell_open(&f, Some("/s"));
        }
    }))])));
    p
}

// ================= Spotlight
pub fn spotlight() -> Page {
    let mut p = Page::default();
    // issue #50: o atalho que abre o Spotlight. "Só a tecla Windows" usa o mesmo ajuste de Ajustes > Teclado
    // (tecla_win_sozinha): a tecla Windows abre o Spotlight no lugar do Launchpad.
    let atalho = popup("Atalho do Spotlight", &["Win+Espaço", "Alt+Espaço", "Ctrl+Espaço", "Só a tecla Windows"], || {
        if setting("tecla_windows_launchpad", "1") != "0" && setting("tecla_win_sozinha", "launchpad") == "spotlight" {
            3
        } else {
            match setting("atalho_spotlight", "win").as_str() {
                "alt" => 1,
                "ctrl" => 2,
                _ => 0,
            }
        }
    }, |i| {
        if i == 3 {
            if setting("tecla_windows_launchpad", "1") == "0" {
                set_setting("tecla_windows_launchpad", "1");
            }
            set_setting("tecla_win_sozinha", "spotlight");
        } else {
            if setting("tecla_win_sozinha", "launchpad") == "spotlight" {
                set_setting("tecla_win_sozinha", "launchpad");
            }
            set_setting("atalho_spotlight", match i {
                1 => "alt",
                2 => "ctrl",
                _ => "win",
            });
        }
    });
    // duas chaves: a frase antiga continua com as traduções que já tem
    let sub = format!("{} {}", tr("Com Alt+Espaço ou Ctrl+Espaço, o Win+Espaço volta a trocar o idioma do teclado no Windows."), tr("Com Só a tecla Windows, apertar a tecla Windows abre o Spotlight no lugar do Launchpad."));
    p.groups.push(g(vec![atalho], "Teclado", &sub));
    p.groups.push(g0(vec![
        toggle("Converter unidades", || setting("spotlight_conversoes", "0") == "1", |on| set_setting("spotlight_conversoes", if on { "1" } else { "0" }), "\"5 ft in cm\" mostra o resultado, sem internet"),
        toggle("Iniciar timers", || setting("spotlight_timer", "0") == "1", |on| set_setting("spotlight_timer", if on { "1" } else { "0" }), "\"timer 10 min\" começa um timer"),
    ]));
    // o Spotlight do Mac tem "Ajudar a melhorar a busca" e as sugestões da web; no WacOS, as do Google (spotlight_google)
    p.groups.push(g0(vec![toggle("Sugestões da web", || setting("spotlight_google", "1") == "1", |on| set_setting("spotlight_google", if on { "1" } else { "0" }), "O que você digita vai para o Google para sugerir pesquisas")]));
    p.groups.push(g(
        palavras_chave(),
        &tr_pick("Atalhos de Palavra-Chave", "Keyword Shortcuts"),
        &tr_pick("Digite a palavra no Spotlight e aperte Tab: \"kl\" + Tab + \"chrome\" lista os processos do Chrome para encerrar. Escolha a ação de cada palavra.", "Type the word in Spotlight and press Tab: \"kl\" + Tab + \"chrome\" lists the Chrome processes to kill. Pick the action for each word."),
    ));
    p.groups.push(g(vec![uri("Permissões de Pesquisa", "ms-settings:search-permissions", 0xE721, C_GRAY), uri("Pesquisa no Windows (Indexação)", "ms-settings:cortana-windowssearch", 0xE8B7, C_BLUE)], "Resultados da Pesquisa", "O Spotlight usa o índice de pesquisa do Windows para achar arquivos."));
    p
}

// os atalhos de palavra-chave do Spotlight (comum::palavras): uma linha por palavra, com a ação num menu
fn atalhos_kw() -> Vec<palavras::Atalho> {
    palavras::ler(&setting(palavras::CHAVE, palavras::PADRAO))
}
fn grava_kw(l: &[palavras::Atalho]) {
    set_setting(palavras::CHAVE, &palavras::gravar(l));
    rebuild();
}
/// "Pesquisar num site": pede o endereço, com {q} onde entra o texto digitado
fn pede_url_kw(palavra: String, atual: String) {
    let pre = if atual.is_empty() { "https://www.example.com/search?q={q}".to_string() } else { atual };
    crate::ask_text(
        &format!("{} \u{201C}{}\u{201D}", tr_pick("Site do atalho", "Website for"), palavra),
        &tr_pick("Endereço da pesquisa do site. {q} vira o texto digitado no Spotlight.", "The site's search address. {q} becomes the text typed in Spotlight."),
        &tr_pick("OK", "OK"),
        false,
        Rc::new(move |u: String| {
            let u = u.trim().to_string();
            if u.is_empty() {
                return;
            }
            let mut l = atalhos_kw();
            if let Some(a) = l.iter_mut().find(|a| a.palavra == palavra) {
                a.acao = palavras::Acao::Url;
                a.arg = u;
            }
            grava_kw(&l);
        }),
        &pre,
    );
}
fn palavras_chave() -> Vec<Row> {
    let mut opts: Vec<String> = palavras::ACOES.iter().map(|a| a.nome()).collect();
    opts.push(tr_pick("Remover atalho", "Remove shortcut"));
    let mut rows: Vec<Row> = atalhos_kw()
        .into_iter()
        .map(|at| {
            let (pg, ps) = (at.palavra.clone(), at.palavra.clone());
            let mut r = popup_v(
                &at.palavra,
                opts.clone(),
                move || atalhos_kw().iter().find(|a| a.palavra == pg).and_then(|a| palavras::ACOES.iter().position(|x| *x == a.acao)).map(|i| i as i32).unwrap_or(0),
                move |i| {
                    let mut l = atalhos_kw();
                    let Some(pos) = l.iter().position(|a| a.palavra == ps) else { return };
                    match palavras::ACOES.get(i.max(0) as usize).copied() {
                        None => {
                            l.remove(pos);
                            grava_kw(&l);
                        }
                        Some(palavras::Acao::Url) => pede_url_kw(ps.clone(), l[pos].arg.clone()),
                        Some(a) => {
                            l[pos].acao = a;
                            l[pos].arg.clear();
                            grava_kw(&l);
                        }
                    }
                },
            );
            if at.acao == palavras::Acao::Url {
                r.detail = at.arg.clone();
            }
            r
        })
        .collect();
    rows.push(button(
        &tr_pick("Novo atalho", "New shortcut"),
        &tr_pick("Adicionar\u{2026}", "Add\u{2026}"),
        || {
            crate::ask_text(
                &tr_pick("Nova palavra-chave", "New keyword"),
                &tr_pick("Uma palavra curta, sem espaços (ex.: \"tr\"). Depois escolha a ação dela na lista.", "A short word with no spaces (e.g. \"tr\"). Then pick its action in the list."),
                &tr_pick("Adicionar", "Add"),
                false,
                Rc::new(|t: String| {
                    let w = t.trim().to_lowercase();
                    let mut l = atalhos_kw();
                    if !palavras::palavra_valida(&w) || l.iter().any(|a| a.palavra == w) {
                        return;
                    }
                    l.push(palavras::Atalho { palavra: w, acao: palavras::Acao::Google, arg: String::new() });
                    grava_kw(&l);
                }),
                "",
            );
        },
        "",
    ));
    rows.push(button(&tr_pick("Atalhos padrão", "Default shortcuts"), &tr_pick("Restaurar", "Restore"), || {
        set_setting(palavras::CHAVE, palavras::PADRAO);
        rebuild();
    }, "kl, gg, yt, wiki, run, ai"));
    rows
}

// ================= Imagem de Fundo
const FIT_NAMES: [&str; 6] = ["Centralizar", "Lado a Lado", "Esticar", "Ajustar à Tela", "Preencher Tela", "Estender"];
const SLIDE_MINS: [u64; 6] = [1, 5, 15, 30, 60, 1440];
const SLIDE_NAMES: [&str; 6] = ["A cada minuto", "A cada 5 minutos", "A cada 15 minutos", "A cada 30 minutos", "A cada hora", "Todos os dias"];

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
fn folder_display_name(dir: &str) -> String {
    let trimmed = dir.trim_end_matches(['\\', '/']);
    std::path::Path::new(trimmed).file_name().map(|s| s.to_string_lossy().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| trimmed.to_string())
}
fn slide_folders() -> Vec<String> {
    let raw = setting("fundo_pastas", "");
    let mut out = Vec::new();
    for part in raw.split('|') {
        let p = part.trim().trim_end_matches(['\\', '/']);
        if !p.is_empty() && std::path::Path::new(p).is_dir() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(p)) {
            out.push(p.to_string());
        }
    }
    let active = setting("fundo_slideshow", "");
    let ap = active.trim().trim_end_matches(['\\', '/']);
    if !ap.is_empty() && std::path::Path::new(ap).is_dir() && !out.iter().any(|x| x.eq_ignore_ascii_case(ap)) {
        out.push(ap.to_string());
    }
    out
}
fn save_slide_folders(folders: &[String]) {
    set_setting("fundo_pastas", &folders.join("|"));
    invalidar_fundo();
}
fn add_slide_folder(dir: &str) {
    let clean = dir.trim().trim_end_matches(['\\', '/']).to_string();
    if clean.is_empty() || !std::path::Path::new(&clean).is_dir() {
        return;
    }
    let mut folders = slide_folders();
    if !folders.iter().any(|x| x.eq_ignore_ascii_case(&clean)) {
        folders.push(clean.clone());
    }
    save_slide_folders(&folders);
    start_slideshow(&clean);
}
fn remove_slide_folder(dir: &str) {
    let clean = dir.trim().trim_end_matches(['\\', '/']);
    let folders: Vec<String> = slide_folders().into_iter().filter(|x| !x.eq_ignore_ascii_case(clean)).collect();
    save_slide_folders(&folders);
    if setting("fundo_slideshow", "").trim().trim_end_matches(['\\', '/']).eq_ignore_ascii_case(clean) {
        set_setting("fundo_slideshow", "");
    }
}
fn active_slideshow() -> Option<String> {
    let raw = setting("fundo_slideshow", "");
    let clean = raw.trim().trim_end_matches(['\\', '/']);
    if !clean.is_empty() && std::path::Path::new(clean).is_dir() {
        Some(clean.to_string())
    } else {
        None
    }
}
fn slide_min_index() -> i32 {
    let cur: u64 = setting("fundo_slide_min", "30").trim().parse().unwrap_or(30);
    SLIDE_MINS.iter().position(|&m| m == cur).unwrap_or(3) as i32
}
fn start_slideshow(dir: &str) {
    sem_dinamico();
    let clean = dir.trim().trim_end_matches(['\\', '/']);
    let imgs = list_images(clean);
    if !imgs.is_empty() {
        let cur = sys::wallpaper_alvo_rapido();
        let rand = setting("fundo_slide_rand", "1") != "0";
        let chosen = if imgs.iter().any(|p| p.eq_ignore_ascii_case(&cur)) {
            cur
        } else if rand && imgs.len() > 1 {
            let seed = (unix_now() ^ (unsafe { GetTickCount() } as u64)) as usize;
            imgs[seed % imgs.len()].clone()
        } else {
            imgs[0].clone()
        };
        sys::set_wallpaper(&chosen);
    }
    set_setting("fundo_dinamico", "");
    set_setting("fundo_slideshow", clean);
    set_setting("fundo_slide_at", &unix_now().to_string());
    if setting("fundo_slide_min", "").is_empty() {
        set_setting("fundo_slide_min", "30");
    }
    if setting("fundo_slide_rand", "").is_empty() {
        set_setting("fundo_slide_rand", "1");
    }
}
// ================= papel de parede dinâmico (o Shell toca: rust-teste/shell/src/papel_din.rs)
/// escolheu um papel de parede parado: o dinâmico sai (senão o Shell continuava mostrando o vídeo por cima)
fn sem_dinamico() {
    if !setting("papel_dinamico", "").is_empty() {
        set_setting("papel_dinamico", "");
    }
}
fn ler_json(p: &str) -> Option<serde_json::Value> {
    let t = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()
}
/// o nome para mostrar: o título do projeto (Wallpaper Engine / Lively) ou o nome do arquivo
fn dinamico_nome(p: &str) -> String {
    if p.is_empty() {
        return String::new();
    }
    let dir = if std::path::Path::new(p).is_dir() { p.to_string() } else { String::new() };
    for (f, k) in [("project.json", "title"), ("LivelyInfo.json", "Title")] {
        if let Some(t) = ler_json(&format!("{dir}\\{f}")).and_then(|v| v[k].as_str().map(|s| s.to_string())).filter(|t| !dir.is_empty() && !t.is_empty()) {
            return t;
        }
    }
    std::path::Path::new(p).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string())
}
/// um arquivo do LivelyInfo.json: relativo à pasta do papel ou um caminho inteiro; o caminho inteiro que não existe mais
/// (a biblioteca mudou de lugar, a versão da Loja) vale o mesmo nome dentro da pasta do papel
fn lively_arquivo(pasta: &str, f: &str) -> String {
    let a = if f.contains(":\\") || f.contains(":/") || f.starts_with("\\\\") { f.to_string() } else { format!("{pasta}\\{}", f.replace('/', "\\")) };
    if f.is_empty() || std::path::Path::new(&a).exists() {
        return a;
    }
    std::path::Path::new(&f.replace('/', "\\")).file_name().map(|n| format!("{pasta}\\{}", n.to_string_lossy())).filter(|b| std::path::Path::new(b).exists()).unwrap_or(a)
}
/// um papel da biblioteca do Lively que o papel dinâmico toca: (título, miniatura). Vídeo e GIF (7, 8, 10 com o arquivo
/// no PC, 11 animado), página web (1, 2 e o endereço 3) e programa (0, 5, 6, 9); o resto (BizHawk, foto parada, vídeo da
/// internet) fica de fora. Só lê o LivelyInfo.json, nada do Lively é mexido
fn lively_item(p: &str) -> Option<(String, String)> {
    let v = ler_json(&format!("{p}\\LivelyInfo.json"))?;
    let c = |k: &str| v[k].as_str().or_else(|| v[k.to_lowercase()].as_str()).unwrap_or("").to_string();
    let tipo = v["Type"].as_i64().or_else(|| v["type"].as_i64()).unwrap_or(-1);
    let file = c("FileName");
    let arq = lively_arquivo(p, &file);
    let existe = !file.is_empty() && std::path::Path::new(&arq).exists();
    let ext = std::path::Path::new(&arq).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let toca = match tipo {
        7 | 8 | 10 | 1 | 2 => existe,
        11 => existe && matches!(ext.as_str(), "gif" | "webp" | "png" | "apng"),
        0 | 5 | 6 | 9 => existe && ext == "exe",
        3 => file.starts_with("http"),
        _ => false,
    };
    if !toca {
        return None;
    }
    let mut previa = String::new();
    for f in [c("Thumbnail"), c("Preview")] {
        let a = lively_arquivo(p, &f);
        let e = std::path::Path::new(&a).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !f.is_empty() && std::path::Path::new(&a).exists() && matches!(e.as_str(), "jpg" | "jpeg" | "png" | "bmp" | "gif" | "webp") {
            previa = a;
            break;
        }
    }
    if previa.is_empty() {
        // as que o próprio Lively grava na pasta do papel
        previa = ["lively_t.jpg", "lively_t.png", "thumbnail.jpg", "thumbnail.png", "lively_p.gif", "preview.gif", "preview.jpg"].iter().map(|n| format!("{p}\\{n}")).find(|a| std::path::Path::new(a).exists()).unwrap_or_default();
    }
    // a miniatura de um vídeo sem imagem nenhuma: o próprio vídeo (o Windows dá o quadro dele)
    if previa.is_empty() && matches!(tipo, 7 | 10) {
        previa = arq;
    }
    let titulo = Some(c("Title")).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| std::path::Path::new(p).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default());
    Some((titulo, previa))
}
/// os papéis da biblioteca do Lively Wallpaper (o do instalador, o da Microsoft Store e a pasta escolhida nele) que o
/// papel dinâmico toca: (pasta, título, miniatura)
fn projetos_lively() -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for raiz in comum::pastas_lively() {
        let Ok(rd) = std::fs::read_dir(&raiz) else { continue };
        let mut pastas: Vec<String> = rd.filter_map(|e| e.ok()).filter(|e| e.path().is_dir()).map(|e| e.path().to_string_lossy().into_owned()).collect();
        pastas.sort();
        for p in pastas {
            if out.len() >= 200 {
                return out;
            }
            if let Some((t, pv)) = lively_item(&p) {
                out.push((p, t, pv));
            }
        }
    }
    out
}
/// os projetos do Wallpaper Engine achados no PC (Steam Workshop e os que vêm com ele): (pasta, título, prévia)
fn projetos_dinamicos() -> Vec<(String, String, String)> {
    let junta = |d: &str, f: &str| format!("{d}\\{}", f.replace('/', "\\"));
    let mut pastas: Vec<String> = Vec::new();
    let mut steams = vec!["C:\\Program Files (x86)\\Steam".to_string(), "C:\\Program Files\\Steam".to_string()];
    for raiz in steams.clone() {
        // as outras bibliotecas da Steam (outras unidades)
        if let Ok(t) = std::fs::read_to_string(format!("{raiz}\\steamapps\\libraryfolders.vdf")) {
            for l in t.lines() {
                if let Some(r) = l.trim().strip_prefix("\"path\"") {
                    let p = r.trim().trim_matches('"').replace("\\\\", "\\");
                    if !p.is_empty() && !steams.iter().any(|s| s.eq_ignore_ascii_case(&p)) {
                        steams.push(p);
                    }
                }
            }
        }
    }
    let raizes: Vec<String> = steams.iter().flat_map(|s| [format!("{s}\\steamapps\\workshop\\content\\431960"), format!("{s}\\steamapps\\common\\wallpaper_engine\\projects\\myprojects")]).collect();
    for r in raizes {
        if let Ok(rd) = std::fs::read_dir(&r) {
            pastas.extend(rd.filter_map(|e| e.ok()).map(|e| e.path().to_string_lossy().into_owned()));
        }
    }
    let mut out = Vec::new();
    for p in pastas.into_iter().take(200) {
        let Some(v) = ler_json(&format!("{p}\\project.json")) else { continue };
        let (titulo, previa) = (v["title"].as_str().unwrap_or("").to_string(), v["preview"].as_str().map(|f| junta(&p, f)).unwrap_or_default());
        let titulo = if titulo.is_empty() { std::path::Path::new(&p).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default() } else { titulo };
        out.push((p, titulo, previa));
    }
    out
}
/// as pastas adicionadas (pasta do Wallpaper Engine, do Lively ou de vídeos): uma seção cada na grade
fn pastas_dinamicas() -> Vec<String> {
    setting("papel_dinamico_pastas", "").split('|').map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && std::path::Path::new(s).is_dir()).collect()
}
fn grava_pastas_dinamicas(v: &[String]) {
    set_setting("papel_dinamico_pastas", &v.join("|"));
}
fn e_projeto(dir: &str) -> bool {
    std::path::Path::new(&format!("{dir}\\project.json")).exists() || std::path::Path::new(&format!("{dir}\\LivelyInfo.json")).exists()
}
const EXT_DINAMICO: [&str; 9] = ["mp4", "m4v", "webm", "mov", "mkv", "wmv", "avi", "gif", "heic"];
/// o que uma pasta adicionada oferece: (caminho para o papel dinâmico, nome, prévia). Os projetos do Wallpaper Engine /
/// Lively dentro dela (aceita a pasta da Steam, a do Wallpaper Engine, a do Workshop 431960 ou a de um projeto) e os
/// vídeos e GIFs soltos nela (a miniatura do vídeo vem do Windows)
fn itens_da_pasta(dir: &str) -> Vec<(String, String, String)> {
    let junta = |d: &str, f: &str| format!("{d}\\{}", f.replace('/', "\\"));
    let base = dir.trim_end_matches(['\\', '/']);
    let mut raizes = vec![base.to_string()];
    for sub in ["steamapps\\workshop\\content\\431960", "workshop\\content\\431960", "content\\431960", "431960", "projects\\myprojects", "Library\\wallpapers", "wallpapers", "..\\..\\workshop\\content\\431960"] {
        let p = format!("{base}\\{sub}");
        if std::path::Path::new(&p).is_dir() {
            raizes.push(p);
        }
    }
    let mut out = Vec::new();
    for r in &raizes {
        let Ok(rd) = std::fs::read_dir(r) else { continue };
        let mut nomes: Vec<std::path::PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        nomes.sort();
        for p in nomes {
            if out.len() >= 300 {
                break;
            }
            let ps = p.to_string_lossy().into_owned();
            if p.is_dir() {
                let (titulo, previa) = if let Some(v) = ler_json(&format!("{ps}\\project.json")) {
                    (v["title"].as_str().unwrap_or("").to_string(), v["preview"].as_str().map(|f| junta(&ps, f)).unwrap_or_default())
                } else if std::path::Path::new(&format!("{ps}\\LivelyInfo.json")).exists() {
                    // do Lively: só os que o papel dinâmico toca
                    let Some(x) = lively_item(&ps) else { continue };
                    x
                } else {
                    continue;
                };
                let titulo = if titulo.is_empty() { p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default() } else { titulo };
                out.push((ps, titulo, previa));
            } else if r == &raizes[0] {
                let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                if EXT_DINAMICO.contains(&ext.as_str()) {
                    out.push((ps.clone(), file_stem(&ps), ps));
                }
            }
        }
    }
    out
}
fn dinamico_arquivo() {
    unsafe {
        if let Ok(d) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_ALL) {
            let (n, f) = (wz(&tr("Papéis de parede dinâmicos")), wz("*.mp4;*.m4v;*.webm;*.mov;*.mkv;*.wmv;*.avi;*.gif;*.webp;*.png;*.apng;*.heic;*.heif;*.html;*.htm;project.json;LivelyInfo.json"));
            let spec = [COMDLG_FILTERSPEC { pszName: pc(&n), pszSpec: pc(&f) }];
            let _ = d.SetFileTypes(&spec);
            if d.Show(window()).is_ok() {
                if let Ok(it) = d.GetResult() {
                    if let Ok(p) = it.GetDisplayName(SIGDN_FILESYSPATH) {
                        set_setting("papel_dinamico", &from_w(p.as_wide()));
                        CoTaskMemFree(Some(p.0 as *const c_void));
                    }
                }
            }
        }
    }
    rebuild();
}
fn dinamico_pasta() {
    unsafe {
        if let Ok(d) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_ALL) {
            let o = d.GetOptions().unwrap_or_default();
            let _ = d.SetOptions(o | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
            let t = wz(&tr("Adicionar Pasta…"));
            let _ = d.SetTitle(pc(&t));
            if d.Show(window()).is_ok() {
                if let Ok(it) = d.GetResult() {
                    if let Ok(p) = it.GetDisplayName(SIGDN_FILESYSPATH) {
                        let dir = from_w(p.as_wide());
                        CoTaskMemFree(Some(p.0 as *const c_void));
                        if e_projeto(&dir) || itens_da_pasta(&dir).is_empty() {
                            // um projeto só (ou nada para listar): vira o papel dinâmico na hora
                            set_setting("papel_dinamico", &dir);
                        } else {
                            // a pasta do Wallpaper Engine ou de vídeos: uma seção na grade para escolher
                            let mut v = pastas_dinamicas();
                            if !v.iter().any(|x| x.eq_ignore_ascii_case(&dir)) {
                                v.push(dir.clone());
                                grava_pastas_dinamicas(&v);
                            }
                            invalidar_fundo();
                        }
                    }
                }
            }
        }
    }
    rebuild();
}
/// a seção Dinâmico da página Papel de Parede: o que toca, escolher arquivo ou pasta, som e pausas
fn dinamico_grupos(nome_lido: &str) -> Vec<Group> {
    let atual = setting("papel_dinamico", "");
    // o nome (título do project.json / LivelyInfo.json) vem da thread; até chegar, o nome do arquivo, sem ler nada
    let nome_v = if atual.is_empty() {
        tr("Nenhum")
    } else if !nome_lido.is_empty() {
        nome_lido.to_string()
    } else {
        std::path::Path::new(&atual).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| atual.clone())
    };
    let mut nome = value_s("Papel de parede dinâmico", &nome_v);
    nome.literal_value = true;
    let mut rows = vec![nome];
    if !atual.is_empty() {
        rows.push(flag("Tocar o som do papel de parede", "papel_dinamico_som", "0", ""));
        rows.push(flag("Pausar quando um app cobre a mesa", "papel_dinamico_pausar_cobertura", "1", ""));
        rows.push(flag("Pausar na economia de energia", "papel_dinamico_pausar_economia", "1", ""));
        rows.push(flag("Pausar o papel de parede dinâmico", "papel_dinamico_pausado", "0", ""));
    }
    rows.push(note("Vídeos (MP4, WebM, MOV, MKV, WMV), GIF, WebP e PNG animados, HEIC dinâmico do macOS, páginas web e pastas do Wallpaper Engine e do Lively (as cenas do Wallpaper Engine mostram só a prévia). Ele pausa sozinho quando um app ou jogo cobre a mesa."));
    rows.push(note("Escolher Arquivo… usa um vídeo avulso. Adicionar Pasta… aceita a pasta do Wallpaper Engine (a da Steam ou a do Workshop) ou uma pasta de vídeos: os papéis dela aparecem embaixo, cada pasta numa seção, para escolher com um clique."));
    let mut bs: Vec<(&str, F0)> = vec![("Escolher Arquivo…", f0(dinamico_arquivo)), ("Adicionar Pasta…", f0(dinamico_pasta))];
    if !atual.is_empty() {
        bs.push((
            "Remover",
            f0(|| {
                set_setting("papel_dinamico", "");
                rebuild();
            }),
        ));
    }
    vec![g(rows, "Papel de Parede Dinâmico", ""), plain(buttons(bs))]
}
fn add_photo_file() {
    unsafe {
        if let Ok(d) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_ALL) {
            let (n, f) = (wz(&tr("Imagens")), wz("*.jpg;*.jpeg;*.png;*.bmp;*.webp"));
            let spec = [COMDLG_FILTERSPEC { pszName: pc(&n), pszSpec: pc(&f) }];
            let _ = d.SetFileTypes(&spec);
            if d.Show(window()).is_ok() {
                if let Ok(it) = d.GetResult() {
                    if let Ok(p) = it.GetDisplayName(SIGDN_FILESYSPATH) {
                        sys::set_wallpaper(&from_w(p.as_wide()));
                        sem_dinamico();
                        CoTaskMemFree(Some(p.0 as *const c_void));
                    }
                }
            }
        }
    }
    rebuild();
}
fn add_photo_folder() {
    unsafe {
        if let Ok(d) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_ALL) {
            let o = d.GetOptions().unwrap_or_default();
            let _ = d.SetOptions(o | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
            let t = wz(&tr("Escolher Pasta…"));
            let _ = d.SetTitle(pc(&t));
            if d.Show(window()).is_ok() {
                if let Ok(it) = d.GetResult() {
                    if let Ok(p) = it.GetDisplayName(SIGDN_FILESYSPATH) {
                        add_slide_folder(&from_w(p.as_wide()));
                        CoTaskMemFree(Some(p.0 as *const c_void));
                    }
                }
            }
        }
    }
    rebuild();
}
fn add_photo_menu(anchor: RectF) {
    let opts: [(&str, u16); 2] = [("Escolher Arquivo…", 0xE91B), ("Escolher Pasta…", 0xE8B7)];
    match crate::menu_icons(anchor, &opts, -1) {
        0 => add_photo_file(),
        1 => add_photo_folder(),
        _ => {}
    }
}
/// ícone macOS "photo.badge.plus" (foto com montanhas, sol e selo + no canto) centralizado, com rótulo embaixo
unsafe fn draw_add_photo_tile(c: &Ctx, t: RectF, label: &str) {
    use crate::wallpaper_grid::LABEL;
    use comum::windows::Win32::Graphics::Direct2D::Common::{D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED};
    let tile_bg = if c.dark { col(0.20, 0.20, 0.21, 1.0) } else { col(0.92, 0.92, 0.93, 1.0) };
    let cx = (t.left + t.right) / 2.0;
    let cy = (t.top + t.bottom) / 2.0;
    let fr = rf(cx - 14.0, cy - 10.0, cx + 12.0, cy + 10.0);
    let pushed = push_round(c, fr, 3.5);
    // sol e duas montanhas preenchidas dentro da moldura (como SF Symbol photo.badge.plus)
    fill_ellipse(c, pt(fr.left + 7.2, fr.top + 6.2), 2.1, c.text2);
    if let Ok(fac) = c.rt.GetFactory() {
        if let Ok(geo) = fac.CreatePathGeometry() {
            if let Ok(sink) = geo.Open() {
                sink.BeginFigure(pt(fr.left + 1.0, fr.bottom), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLines(&[
                    pt(fr.left + 8.5, fr.top + 10.8),
                    pt(fr.left + 13.0, fr.top + 14.8),
                    pt(fr.left + 18.2, fr.top + 8.8),
                    pt(fr.right, fr.bottom),
                ]);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sink.Close();
                c.br.SetColor(&c.text2);
                c.rt.FillGeometry(&geo, &c.br, None);
            }
        }
    }
    if pushed {
        c.rt.PopLayer();
    }
    stroke_rr(c, fr, 3.5, c.text2, 1.6);
    // recorte + círculo com "+" no canto inferior direito
    let bp = pt(fr.right + 0.5, fr.bottom - 0.5);
    fill_ellipse(c, bp, 7.6, tile_bg);
    fill_ellipse(c, bp, 5.8, c.text2);
    c.br.SetColor(&tile_bg);
    c.rt.FillRectangle(&rf(bp.x - 0.9, bp.y - 3.3, bp.x + 0.9, bp.y + 3.3), &c.br);
    c.rt.FillRectangle(&rf(bp.x - 3.3, bp.y - 0.9, bp.x + 3.3, bp.y + 0.9), &c.br);
    text(c, label, rf(t.left, t.bottom + 3.0, t.right, t.bottom + LABEL), &c.note_center, c.text);
}
/// ícone circular de 2 setas do macOS (Embaralhar / Apresentação de slides)
unsafe fn draw_shuffle_badge(c: &Ctx, cx: f32, cy: f32, r: f32) {
    use comum::windows::Win32::Graphics::Direct2D::Common::{D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN};
    fill_ellipse(c, pt(cx, cy), r + 5.5, col(0.0, 0.0, 0.0, 0.34));
    let Ok(fac) = c.rt.GetFactory() else { return };
    let sw = (r * 0.24).max(2.2);
    let ah = sw * 2.0;
    let draw_arc = |a0_deg: f32, a1_deg: f32| {
        let Ok(geo) = fac.CreatePathGeometry() else { return };
        let Ok(sink) = geo.Open() else { return };
        let (a0, a1) = (a0_deg.to_radians(), a1_deg.to_radians());
        let p0 = pt(cx + r * a0.cos(), cy + r * a0.sin());
        let p1 = pt(cx + r * a1.cos(), cy + r * a1.sin());
        sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: p1,
            size: comum::windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F { width: r, height: r },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        let _ = sink.Close();
        c.br.SetColor(&col(1.0, 1.0, 1.0, 0.96));
        c.rt.DrawGeometry(&geo, &c.br, sw, None);

        // ponta da seta no final do arco (tangente no sentido horário)
        let tx = -a1.sin();
        let ty = a1.cos();
        let nx = a1.cos();
        let ny = a1.sin();
        let tip = pt(p1.x + tx * (ah * 0.65), p1.y + ty * (ah * 0.65));
        let b1 = pt(p1.x - tx * (ah * 0.35) + nx * (ah * 0.62), p1.y - ty * (ah * 0.35) + ny * (ah * 0.62));
        let b2 = pt(p1.x - tx * (ah * 0.35) - nx * (ah * 0.62), p1.y - ty * (ah * 0.35) - ny * (ah * 0.62));
        if let Ok(ag) = fac.CreatePathGeometry() {
            if let Ok(asink) = ag.Open() {
                asink.BeginFigure(tip, D2D1_FIGURE_BEGIN_FILLED);
                asink.AddLines(&[b1, b2]);
                asink.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = asink.Close();
                c.rt.FillGeometry(&ag, &c.br, None);
            }
        }
    };
    draw_arc(205.0, 325.0);
    draw_arc(25.0, 145.0);
}
/// colagem 2×2 com o selo circular de embaralhar no centro (como no Ajustes do macOS)
unsafe fn draw_collage(c: &Ctx, paths: &[String], area: RectF, rad: f32, thumb_px: u32) {
    let pushed = push_round(c, area, rad);
    let (mx, my) = ((area.left + area.right) / 2.0, (area.top + area.bottom) / 2.0);
    match paths.len() {
        0 => {}
        1 => {
            if let Some(b) = bitmap_from_file(&paths[0], thumb_px) {
                draw_cover(c, &b, area, 0.0);
            }
        }
        2 => {
            let rects = [rf(area.left, area.top, mx, area.bottom), rf(mx, area.top, area.right, area.bottom)];
            for (p, r) in paths.iter().zip(rects) {
                if let Some(b) = bitmap_from_file(p, thumb_px) {
                    draw_cover(c, &b, r, 0.0);
                }
            }
        }
        3 => {
            let rects = [
                rf(area.left, area.top, mx, my),
                rf(mx, area.top, area.right, my),
                rf(area.left, my, area.right, area.bottom),
            ];
            for (p, r) in paths.iter().zip(rects) {
                if let Some(b) = bitmap_from_file(p, thumb_px) {
                    draw_cover(c, &b, r, 0.0);
                }
            }
        }
        _ => {
            let rects = [
                rf(area.left, area.top, mx, my),
                rf(mx, area.top, area.right, my),
                rf(area.left, my, mx, area.bottom),
                rf(mx, my, area.right, area.bottom),
            ];
            for (p, r) in paths.iter().take(4).zip(rects) {
                if let Some(b) = bitmap_from_file(p, thumb_px) {
                    draw_cover(c, &b, r, 0.0);
                }
            }
        }
    }
    if pushed {
        c.rt.PopLayer();
    }
    let badge_r = ((area.bottom - area.top) * 0.165).clamp(9.0, 17.0);
    draw_shuffle_badge(c, mx, my, badge_r);
}
unsafe fn draw_checkbox(c: &Ctx, r: RectF, checked: bool) {
    if checked {
        fill_rr(c, r, 4.0, crate::cor_controle(c));
        c.br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
        let inset = 3.2;
        let ir = rf(r.left + inset, r.top + inset, r.right - inset, r.bottom - inset);
        if !simbolo::draw(&c.rt, "checkmark", ir, &c.br.cast().unwrap()) {
            let (x0, y0, x1, y1) = (ir.left, ir.top, ir.right, ir.bottom);
            let mid = pt(x0 + (x1 - x0) * 0.36, y0 + (y1 - y0) * 0.80);
            c.rt.DrawLine(pt(x0 + 0.5, y0 + (y1 - y0) * 0.48), mid, &c.br, 1.8, None);
            c.rt.DrawLine(mid, pt(x1 - 0.5, y0 + (y1 - y0) * 0.16), &c.br, 1.8, None);
        }
    } else {
        fill_rr(c, r, 4.0, if c.dark { col(1.0, 1.0, 1.0, 0.08) } else { col(0.0, 0.0, 0.0, 0.04) });
        stroke_rr(c, inflate(r, -0.5), 4.0, if c.dark { col(1.0, 1.0, 1.0, 0.28) } else { col(0.0, 0.0, 0.0, 0.25) }, 1.0);
    }
}
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct Item {
    path: String,
    label: String,
    dark: Option<String>, // par claro/escuro: path = versão clara, dark = escura (papel de parede dinâmico)
    collage: Vec<String>, // até 4 imagens quando o quadro é "Embaralhar pasta" (*shuffle*...)
}
#[derive(Clone)]
struct Sec {
    title: String,
    folder: Option<String>, // pasta adicionada pelo usuário (ícone de pasta + opção Remover)
    items: Rc<Vec<Item>>,
}
/// uma seção da grade como a thread a monta (sem Rc, sem tradução: o tr e o Rc ficam na thread da interface)
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct SecDados {
    title: String,
    folder: Option<String>,
    items: Vec<Item>,
    traduzir: bool, // os nomes dos itens passam pelo tr (os Interativos do WacOS)
}
/// os ajustes que decidem o que a página Papel de Parede mostra (lidos na thread da interface, passados à thread)
#[derive(Clone, PartialEq, Default)]
struct FundoEntrada {
    alvo: i32,
    pastas: String,
    slideshow: String,
    din_pastas: String,
    din_atual: String,
}
impl FundoEntrada {
    fn agora() -> Self {
        FundoEntrada {
            alvo: sys::WALL_ALVO.load(std::sync::atomic::Ordering::Relaxed),
            pastas: setting("fundo_pastas", ""),
            slideshow: setting("fundo_slideshow", ""),
            din_pastas: setting("papel_dinamico_pastas", ""),
            din_atual: setting("papel_dinamico", ""),
        }
    }
}
/// tudo o que a página Papel de Parede lê do disco e do Explorador. Montado numa thread, nunca na da interface: com o
/// disco ocupado (uma cópia grande no F:), varrer %LOCALAPPDATA%\Packages\*, a Steam, os project.json e as pastas de
/// papéis levava segundos e o Ajustes parava ao abrir a página (18/12/2026). A página aparece na hora com o que já se
/// sabe (a última varredura, guardada em %LOCALAPPDATA%\WacOS\ajustes-papeis.json) e as seções entram quando chegam.
#[derive(Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
struct FundoDados {
    cur: String,
    fit: i32,
    slide_dir: Option<String>,
    slide_imgs: Vec<String>,
    din_nome: String,
    din_de: String, // o papel dinâmico de que din_nome é o nome
    secs: Vec<SecDados>,
}
struct FundoEstado {
    dados: Option<FundoDados>,
    /// a entrada dos dados acima e quando ficaram prontos (None: só o cache do disco, ainda sem varredura)
    de: Option<(FundoEntrada, std::time::Instant)>,
    rodando: bool,
    disco_lido: bool,
}
static FUNDO: std::sync::Mutex<FundoEstado> = std::sync::Mutex::new(FundoEstado { dados: None, de: None, rodando: false, disco_lido: false });
fn fundo_cache_arq() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("WacOS").join("ajustes-papeis.json")
}
/// uma pasta foi adicionada ou removida: a próxima montagem da página varre de novo (o que já se tem fica à mostra)
fn invalidar_fundo() {
    if let Ok(mut st) = FUNDO.lock() {
        st.de = None;
    }
}
fn slide_folders_de(pastas: &str, slideshow: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in pastas.split('|').chain(std::iter::once(slideshow)) {
        let p = part.trim().trim_end_matches(['\\', '/']);
        if !p.is_empty() && std::path::Path::new(p).is_dir() && !out.iter().any(|x| x.eq_ignore_ascii_case(p)) {
            out.push(p.to_string());
        }
    }
    out
}
/// a varredura (thread própria). `completo`: com os papéis dinâmicos (Interativos, pastas adicionadas, Wallpaper
/// Engine, Lively), os mais lentos
fn varrer_fundo(e: &FundoEntrada, completo: bool) -> FundoDados {
    let slide = e.slideshow.trim().trim_end_matches(['\\', '/']);
    let slide_dir = (!slide.is_empty() && std::path::Path::new(slide).is_dir()).then(|| slide.to_string());
    let slide_imgs = slide_dir.as_deref().map(|d| list_images(d).into_iter().take(4).collect()).unwrap_or_default();
    // o registro, não o IDesktopWallpaper (COM ao Explorador, que pode não voltar): o COM confere depois (conferir_com)
    let cur = sys::wallpaper_alvo_rapido();
    FundoDados {
        secs: build_secs(e, &cur, completo),
        cur,
        fit: sys::wallpaper_fit_rapido(),
        slide_imgs,
        slide_dir,
        din_nome: dinamico_nome(&e.din_atual),
        din_de: e.din_atual.clone(),
    }
}
/// publica o que a thread montou; refaz a página se mudou alguma coisa e no fim de cada varredura (uma vez: se os
/// ajustes mudaram durante ela, a página pede outra; se não, ela está fresca e não pede nada, sem laço)
fn publicar_fundo(d: FundoDados, de: Option<FundoEntrada>) {
    let mudou = {
        let mut st = FUNDO.lock().unwrap();
        let mudou = st.dados.as_ref() != Some(&d) || de.is_some();
        st.dados = Some(d);
        if let Some(e) = de {
            st.de = Some((e, std::time::Instant::now()));
        }
        mudou
    };
    if mudou {
        rebuild();
    }
}
fn iniciar_varredura(e: FundoEntrada) {
    {
        let mut st = FUNDO.lock().unwrap();
        if st.rodando {
            return;
        }
        st.rodando = true;
    }
    let ok = std::thread::Builder::new()
        .name("papeis-de-parede".into())
        .spawn(move || {
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let t0 = std::time::Instant::now();
            // 1) a última varredura guardada no disco (a página abre com ela enquanto a de agora não chega)
            let ler_disco = {
                let mut st = FUNDO.lock().unwrap();
                !std::mem::replace(&mut st.disco_lido, true) && st.dados.is_none()
            };
            if ler_disco {
                if let Some(d) = std::fs::read(fundo_cache_arq()).ok().and_then(|b| serde_json::from_slice::<FundoDados>(&b).ok()) {
                    publicar_fundo(d, None);
                }
            }
            // 2) as fotos (as pastas do macOS, as suas, as de slides); 3) com os papéis dinâmicos
            let rapido = varrer_fundo(&e, false);
            let t1 = t0.elapsed().as_millis();
            publicar_fundo(rapido.clone(), None);
            let mut tudo = rapido;
            tudo.secs = build_secs(&e, &tudo.cur, true);
            let _ = std::fs::create_dir_all(fundo_cache_arq().parent().unwrap());
            if let Ok(j) = serde_json::to_vec(&tudo) {
                let _ = std::fs::write(fundo_cache_arq(), j);
            }
            crate::sentinela::log_linha(&format!("papéis de parede: fotos em {t1} ms, tudo em {} ms (thread)", t0.elapsed().as_millis()));
            if com.is_ok() {
                unsafe { CoUninitialize() };
            }
            // livre antes de publicar: a página refeita pelo publicar já pode pedir outra varredura
            FUNDO.lock().unwrap().rodando = false;
            publicar_fundo(tudo, Some(e.clone()));
            conferir_com(e);
        })
        .is_ok();
    if !ok {
        FUNDO.lock().unwrap().rodando = false;
    }
}
/// o papel e o ajuste pelo IDesktopWallpaper (o que o Explorador mostra de fato), numa thread à parte: se o Explorador
/// não responder, só esta thread fica esperando (a varredura e a interface seguem)
fn conferir_com(e: FundoEntrada) {
    static CONFERINDO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if CONFERINDO.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new().name("papel-explorador".into()).spawn(move || {
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let t0 = std::time::Instant::now();
        let (cur, fit) = (sys::wallpaper_alvo(), sys::wallpaper_fit());
        let ms = t0.elapsed().as_millis();
        if ms >= 1000 {
            crate::sentinela::log_linha(&format!("papéis de parede: o Explorador (IDesktopWallpaper) levou {ms} ms"));
        }
        if com.is_ok() {
            unsafe { CoUninitialize() };
        }
        CONFERINDO.store(false, std::sync::atomic::Ordering::SeqCst);
        let d = {
            let st = FUNDO.lock().unwrap();
            match (&st.dados, &st.de) {
                (Some(d), Some((de, _))) if *de == e && !cur.is_empty() && (d.cur != cur || d.fit != fit) => Some(FundoDados { cur, fit, ..d.clone() }),
                _ => None,
            }
        };
        if let Some(d) = d {
            publicar_fundo(d, None);
        }
    });
}
/// escolheram um papel (sys::set_wallpaper): a página já o marca, sem esperar o Explorador nem a varredura
pub(crate) fn papel_escolhido(p: &str) {
    if let Ok(mut st) = FUNDO.lock() {
        if let Some(d) = st.dados.as_mut() {
            d.cur = p.to_string();
        }
    }
}
/// o que a página mostra agora: na foto, varre na hora (ela desenha uma vez só); na janela, nunca espera
fn dados_fundo() -> FundoDados {
    let e = FundoEntrada::agora();
    if crate::modo_foto() {
        let d = varrer_fundo(&e, true);
        FUNDO.lock().unwrap().dados = Some(d.clone());
        return d;
    }
    let (dados, fresco) = {
        let st = FUNDO.lock().unwrap();
        let fresco = matches!(&st.de, Some((de, at)) if *de == e && at.elapsed().as_secs() < 30);
        (st.dados.clone(), fresco)
    };
    if !fresco {
        iniciar_varredura(e.clone());
    }
    dados.unwrap_or_else(|| FundoDados { fit: DWPOS_FILL.0, ..Default::default() })
}
static OPEN_SECS: Global<BTreeSet<String>> = Global::new(BTreeSet::new());
fn list_images(dir: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_file())
                .map(|e| e.path())
                .filter(|p| p.extension().map(|x| ["jpg", "jpeg", "png", "bmp", "webp"].contains(&x.to_string_lossy().to_lowercase().as_str())).unwrap_or(false))
                .map(|p| p.to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}
// tira "light"/"dark"/"white" do nome: devolve (nome base, é_escuro) se o nome tem a marca
fn variant_of(stem: &str) -> Option<(String, bool)> {
    let low = stem.to_lowercase();
    for (tok, dark) in [("dark", true), ("light", false), ("white", false)] {
        if let Some(i) = low.find(tok) {
            let base = format!("{}{}", &low[..i], &low[i + tok.len()..]);
            let base: String = base.chars().filter(|c| c.is_alphanumeric()).collect();
            return Some((base, dark));
        }
    }
    None
}
// duas imagens do mesmo nome, uma clara e uma escura, viram um só quadro (papel de parede dinâmico)
fn pair_up(items: Vec<Item>) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    let mut used = vec![false; items.len()];
    for i in 0..items.len() {
        if used[i] || items[i].path.starts_with('*') {
            continue;
        }
        let v = variant_of(&file_stem(&items[i].path));
        let mut item = items[i].clone();
        if let Some((base, dark)) = v {
            if let Some(j) = (0..items.len()).find(|&j| j != i && !used[j] && matches!(variant_of(&file_stem(&items[j].path)), Some((b, d)) if b == base && d != dark)) {
                used[j] = true;
                let (l, d) = if dark { (&items[j], &items[i]) } else { (&items[i], &items[j]) };
                item = Item { path: l.path.clone(), label: file_stem(&l.path).to_string(), dark: Some(d.path.clone()), collage: Vec::new() };
                let lab = file_stem(&l.path);
                let lw = lab.to_lowercase();
                let t = ["light", "white"].iter().find_map(|k| lw.find(k).map(|i| (i, k.len())));
                if let Some((i, n)) = t {
                    let r = format!("{}{}", &lab[..i], &lab[i + n..]);
                    let r = r.trim_matches(|c: char| !c.is_alphanumeric()).to_string();
                    if !r.is_empty() {
                        item.label = r;
                    }
                }
            }
        }
        used[i] = true;
        out.push(item);
    }
    for (i, it) in items.iter().enumerate() {
        if it.path.starts_with('*') && !used[i] {
            out.insert(0, it.clone());
        }
    }
    out
}
fn build_secs(e: &FundoEntrada, cur: &str, completo: bool) -> Vec<SecDados> {
    // na pasta Pictures do perfil (fora do OneDrive); se não existir, na pasta Imagens do Windows
    let mut mac_dir = std::env::var("USERPROFILE").map(|p| format!("{p}\\Pictures\\Wallpapers macOS")).unwrap_or_default();
    if mac_dir.is_empty() || !std::path::Path::new(&mac_dir).exists() {
        mac_dir = sys::known_folder(&FOLDERID_Pictures).map(|p| format!("{p}\\Wallpapers macOS")).unwrap_or_default();
    }
    let mut secs = Vec::new();
    // dinâmicos: o primeiro de cada versão vem antes (a fileira fechada mostra Tahoe, Sequoia, Sonoma…)
    const VERS: [&str; 22] = ["Tahoe", "macOS 27", "Sequoia", "Sonoma", "Ventura", "Monterey", "Big Sur", "Catalina", "Mojave", "High Sierra", "Sierra", "El Capitan", "Yosemite", "Mavericks", "Mountain Lion", "Lion", "Snow Leopard", "Leopard", "Tiger", "Panther", "Jaguar", "Cheetah"];
    let (mut dyn_, mut rest) = (Vec::new(), Vec::new());
    for v in VERS {
        for (k, f) in list_images(&format!("{mac_dir}\\{v}")).into_iter().enumerate() {
            let it = Item { path: f, label: v.into(), dark: None, collage: Vec::new() };
            if k == 0 {
                dyn_.push(it);
            } else {
                rest.push(it);
            }
        }
    }
    dyn_.extend(rest);
    if !dyn_.is_empty() {
        secs.push(SecDados { title: "Papéis de Parede Dinâmicos".into(), folder: None, items: dyn_, traduzir: false });
    }
    // suas fotos: as outras pastas de papel de parede (sem as do macOS); "Adicionar Foto…" é o primeiro quadro
    let mut mine = vec![Item { path: "*adicionar*".into(), label: "Adicionar Foto…".into(), dark: None, collage: Vec::new() }];
    let md = mac_dir.to_lowercase();
    for f in sys::wallpaper_choices(cur) {
        if mac_dir.is_empty() || !f.to_lowercase().starts_with(&md) {
            mine.push(Item { label: file_stem(&f), path: f, dark: None, collage: Vec::new() });
        }
    }
    secs.push(SecDados { title: "Suas Fotos".into(), folder: None, items: pair_up(mine), traduzir: false });
    for c in ["Paisagem", "Cidades", "Debaixo d'Água", "Terra"] {
        let a: Vec<Item> = pair_up(list_images(&format!("{mac_dir}\\Aerials\\{c}")).into_iter().map(|f| Item { label: file_stem(&f), path: f, dark: None, collage: Vec::new() }).collect());
        if !a.is_empty() {
            secs.push(SecDados { title: c.into(), folder: None, items: a, traduzir: false });
        }
    }
    let mut mac = Vec::new();
    for f in list_images(&format!("{mac_dir}\\Mac")) {
        // nome do arquivo do site sem resolução e número
        let n = file_stem(&f);
        let mut parts: Vec<String> = n.split(['-', '_']).filter(|s| !s.is_empty()).map(|s| s.to_string()).collect();
        while parts.last().map(|p| p.chars().next().unwrap().is_ascii_digit()).unwrap_or(false) {
            parts.pop();
        }
        let nice: Vec<String> = parts
            .iter()
            .take(3)
            .map(|w2| match w2.as_str() {
                "macos" => "macOS".into(),
                "imac" => "iMac".into(),
                "macbook" => "MacBook".into(),
                _ => idioma::cap(w2),
            })
            .collect();
        mac.push(Item { path: f, label: nice.join(" "), dark: None, collage: Vec::new() });
    }
    if !mac.is_empty() {
        secs.push(SecDados { title: "Mac".into(), folder: None, items: mac, traduzir: false });
    }
    // pastas de fotos adicionadas pelo usuário (como no Ajustes do macOS: 1º quadro = colagem 2×2 com Embaralhar)
    for dir in slide_folders_de(&e.pastas, &e.slideshow) {
        let imgs = list_images(&dir);
        let mut items = Vec::with_capacity(imgs.len() + 1);
        items.push(Item {
            path: format!("*shuffle*{dir}"),
            label: "Embaralhar".into(), // traduzido na thread da interface
            dark: None,
            collage: imgs.iter().take(4).cloned().collect(),
        });
        for f in imgs {
            items.push(Item { label: file_stem(&f), path: f, dark: None, collage: Vec::new() });
        }
        secs.push(SecDados { title: folder_display_name(&dir), folder: Some(dir), items, traduzir: false });
    }
    if !completo {
        return secs;
    }
    // os papéis interativos que vêm com o WacOS (bin\papeis: páginas que reagem ao mouse e ao clique)
    let papeis = [comum::exe_dir().join("papeis"), comum::install_dir().join("bin").join("papeis")].into_iter().find(|p| p.is_dir());
    if let Some(dir) = papeis {
        let it: Vec<Item> = itens_da_pasta(&dir.to_string_lossy()).into_iter().map(|(p, t, pv)| Item { path: format!("*dinamico*{p}"), label: t, dark: None, collage: if pv.is_empty() { Vec::new() } else { vec![pv] } }).collect();
        if !it.is_empty() {
            secs.push(SecDados { title: "Interativos do WacOS".into(), folder: None, items: it, traduzir: true });
        }
    }
    // as pastas adicionadas no papel dinâmico (Wallpaper Engine, Lively, vídeos): uma seção cada, com Remover
    for dir in e.din_pastas.split('|').map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && std::path::Path::new(s).is_dir()) {
        let it: Vec<Item> = itens_da_pasta(&dir).into_iter().map(|(p, t, pv)| Item { path: format!("*dinamico*{p}"), label: t, dark: None, collage: if pv.is_empty() { Vec::new() } else { vec![pv] } }).collect();
        secs.push(SecDados { title: folder_display_name(&dir), folder: Some(format!("*dinamica*{dir}")), items: it, traduzir: false });
    }
    // os projetos do Wallpaper Engine e os papéis do Lively instalados: um clique vira o papel de parede dinâmico
    let item = |(p, t, pv): (String, String, String)| Item { path: format!("*dinamico*{p}"), label: t, dark: None, collage: if pv.is_empty() { Vec::new() } else { vec![pv] } };
    let proj: Vec<Item> = projetos_dinamicos().into_iter().map(item).collect();
    if !proj.is_empty() {
        secs.push(SecDados { title: "Wallpaper Engine".into(), folder: None, items: proj, traduzir: false });
    }
    let lively: Vec<Item> = projetos_lively().into_iter().map(item).collect();
    if !lively.is_empty() {
        secs.push(SecDados { title: "Lively Wallpaper".into(), folder: None, items: lively, traduzir: false });
    }
    secs
}
struct FundoHead {
    thumb: RectF,
    card: RectF,
    row_fit: RectF,
    row_interval: RectF,
    row_random: RectF,
    b1: RectF,
    b2: RectF,
}
fn fundo_layout(rr: RectF, slide: bool, rand_w: f32) -> FundoHead {
    let thumb = rf(rr.left, rr.top + 6.0, rr.left + 190.0, rr.top + 6.0 + 112.0);
    let card_h = if slide { 104.0 } else { 50.0 };
    let card = rf(thumb.right + 16.0, rr.top + 6.0, rr.right, rr.top + 6.0 + card_h);
    let row_fit = rf(card.left, card.top, card.right, card.top + if slide { 44.0 } else { 50.0 });
    let (row_interval, row_random) = if slide {
        let r2_top = card.top + 44.0;
        let rand_box_w = (22.0 + rand_w + 14.0).min((card.right - card.left) * 0.45);
        let row_random = rf(card.right - rand_box_w, r2_top + 22.0, card.right, card.bottom);
        let row_interval = rf(card.left, r2_top + 22.0, row_random.left - 4.0, card.bottom);
        (row_interval, row_random)
    } else {
        (rf(0.0, 0.0, 0.0, 0.0), rf(0.0, 0.0, 0.0, 0.0))
    };
    // botões embaixo da caixa, alinhados à direita dela (sem passar por cima da imagem em janela estreita)
    let bw = 146f32.min((card.right - card.left - 10.0) / 2.0);
    let b2 = rf(card.right - bw, card.bottom + 12.0, card.right, card.bottom + 38.0);
    let b1 = rf(b2.left - 10.0 - bw, card.bottom + 12.0, b2.left - 10.0, card.bottom + 38.0);
    FundoHead { thumb, card, row_fit, row_interval, row_random, b1, b2 }
}
pub fn fundo() -> Page {
    let mut p = Page::default();
    // papel de parede por monitor: com 2+ monitores, "Aplicar em" escolhe todos ou um só (sys::WALL_ALVO)
    let mons = sys::wall_monitors();
    if sys::WALL_ALVO.load(std::sync::atomic::Ordering::Relaxed) as usize > mons.len() || mons.len() < 2 {
        sys::WALL_ALVO.store(0, std::sync::atomic::Ordering::Relaxed);
    }
    // o papel atual, o ajuste, a pasta de slides e as seções vêm da thread (dados_fundo): nada de disco nem de COM aqui
    let dados = dados_fundo();
    let cur = dados.cur.clone();
    let slide_dir = dados.slide_dir.clone();
    let slide_imgs: Rc<Vec<String>> = Rc::new(dados.slide_imgs.clone());
    let slide_idx = slide_min_index();
    let slide_rand = setting("fundo_slide_rand", "1") != "0";
    // o ajuste (Preencher, Ajustar...) lido aqui, ao montar a página: no desenho ele era uma chamada COM ao Explorador
    // (IDesktopWallpaper) a cada quadro, que processa mensagens enquanto espera e deixava outro desenho começar no meio
    // deste: a página Papel de Parede piscava (02/12/2026)
    let fit_atual = dados.fit;
    // como no macOS 26: a imagem atual (ou colagem 2×2 de embaralhar) à esquerda; à direita, numa caixa, nome + ajuste
    // (e a linha Embaralhar quando uma pasta estiver ativa), e embaixo os botões
    let (c1, sd1, si1) = (cur.clone(), slide_dir.clone(), slide_imgs.clone());
    let head_h = if slide_dir.is_some() { 164.0 } else { 128.0 };
    let head = custom(head_h, move |c, rr| unsafe {
        let rand_w = crate::text_width("Aleatoriamente", &c.body);
        let lo = fundo_layout(rr, sd1.is_some(), rand_w);
        fill_rr(c, lo.thumb, 8.0, if c.dark { col(1.0, 1.0, 1.0, 0.08) } else { col(0.0, 0.0, 0.0, 0.06) });
        if sd1.is_some() && !si1.is_empty() {
            draw_collage(c, &si1, lo.thumb, 8.0, 256);
        } else if let Some(b) = bitmap_from_file(&c1, 400) {
            draw_cover(c, &b, lo.thumb, 8.0);
        }
        fill_rr(c, lo.card, 12.0, c.group);
        let name = if let Some(ref d) = sd1 {
            folder_display_name(d)
        } else {
            let n = file_stem(&c1);
            if n.is_empty() { tr("Imagem de fundo") } else { n }
        };
        let fit = FIT_NAMES[fit_atual.clamp(0, 5) as usize];
        let fw = crate::text_width(fit, &c.body);
        crate::text_raw(c, &name, rf(lo.row_fit.left + 12.0, lo.row_fit.top, lo.row_fit.right - fw - 44.0, lo.row_fit.bottom), &c.body, c.text);
        text(c, fit, rf(lo.row_fit.right - 36.0 - fw, lo.row_fit.top, lo.row_fit.right - 28.0, lo.row_fit.bottom), &c.body, c.text);
        popup_badge(c, lo.row_fit.right - 18.0, (lo.row_fit.top + lo.row_fit.bottom) / 2.0);
        if sd1.is_some() {
            // linha divisória entre o nome da pasta e os controles de Embaralhar (como no macOS)
            c.br.SetColor(&c.line);
            c.rt.DrawLine(pt(lo.card.left + 12.0, lo.row_fit.bottom), pt(lo.card.right - 12.0, lo.row_fit.bottom), &c.br, 1.0, None);
            text(c, "Embaralhar", rf(lo.card.left + 12.0, lo.row_fit.bottom + 4.0, lo.card.right - 12.0, lo.row_fit.bottom + 24.0), &c.body, c.text);
            let iv = SLIDE_NAMES[slide_idx.clamp(0, 5) as usize];
            let iw = crate::text_width(iv, &c.body);
            let cy = (lo.row_interval.top + lo.row_interval.bottom) / 2.0;
            let badge_x = lo.row_interval.right - 16.0;
            let iv_left = (badge_x - 16.0 - iw).max(lo.card.left + 12.0);
            text(c, iv, rf(iv_left, lo.row_interval.top, badge_x - 14.0, lo.row_interval.bottom), &c.body, c.text);
            popup_badge(c, badge_x, cy);
            let cb = rf(lo.row_random.left + 2.0, cy - 8.0, lo.row_random.left + 18.0, cy + 8.0);
            draw_checkbox(c, cb, slide_rand);
            text(c, "Aleatoriamente", rf(cb.right + 6.0, lo.row_random.top, lo.row_random.right - 6.0, lo.row_random.bottom), &c.body, c.text);
        }
        button_face(c, lo.b1, "Protetor de Tela…");
        button_face(c, lo.b2, "Adicionar Foto…");
    });
    let sd2 = slide_dir.clone();
    let head = on_click_at(head, move |p, rr| {
        let rand_w = crate::text_width("Aleatoriamente", &crate::body_font());
        let lo = fundo_layout(rr, sd2.is_some(), rand_w);
        let inn = |r: RectF| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
        if inn(lo.row_fit) {
            let opts: Vec<String> = FIT_NAMES.iter().map(|s| s.to_string()).collect();
            let k = menu(rf(lo.row_fit.right - 160.0, lo.row_fit.top, lo.row_fit.right, lo.row_fit.bottom), &opts, fit_atual);
            if k >= 0 {
                sys::set_wallpaper_fit(k);
                rebuild();
            }
        } else if sd2.is_some() && inn(lo.row_interval) {
            let opts: Vec<String> = SLIDE_NAMES.iter().map(|s| s.to_string()).collect();
            let k = menu(rf(lo.row_interval.right - 170.0, lo.row_interval.top, lo.row_interval.right, lo.row_interval.bottom), &opts, slide_min_index());
            if (0..SLIDE_MINS.len() as i32).contains(&k) {
                set_setting("fundo_slide_min", &SLIDE_MINS[k as usize].to_string());
                set_setting("fundo_slide_at", &unix_now().to_string());
                rebuild();
            }
        } else if sd2.is_some() && inn(lo.row_random) {
            let next = setting("fundo_slide_rand", "1") == "0";
            set_setting("fundo_slide_rand", if next { "1" } else { "0" });
            rebuild();
        } else if inn(lo.b1) {
            push_page("Protetor de Tela", protetor);
        } else if inn(lo.b2) {
            add_photo_menu(lo.b2);
        }
    });
    p.groups.push(plain(head));
    p.groups.push(g(vec![note("Dica: adicione 2 papéis de parede com o mesmo nome, um escuro e um claro (com \"dark\" e \"light\" ou \"white\" no nome, por exemplo praia-dark.jpg e praia-light.jpg). Eles viram um papel de parede dinâmico, que muda sozinho com o tema Claro ou Escuro.")], "", ""));
    if mons.len() > 1 {
        let mut opts = vec![tr("Todos os monitores")];
        for (i, m) in mons.iter().enumerate() {
            let n = if m.nome.is_empty() { String::new() } else { format!(" ({})", m.nome) };
            opts.push(format!("{} {}{}{}", tr("Monitor"), i + 1, n, if m.primary { format!(" · {}", tr("Principal")) } else { String::new() }));
        }
        let alvo = popup_v("Aplicar em", opts, || sys::WALL_ALVO.load(std::sync::atomic::Ordering::Relaxed), |i| {
            sys::WALL_ALVO.store(i.max(0), std::sync::atomic::Ordering::Relaxed);
            rebuild();
        });
        p.groups.push(g(vec![alvo], "", "Escolha um monitor para ele ter um papel de parede só dele. \"Todos os monitores\" volta a usar o mesmo em todos."));
    }
    // papel de parede dinâmico próprio: vídeo, GIF, HEIC do macOS, Wallpaper Engine, Lively
    p.groups.extend(dinamico_grupos(if dados.din_de == setting("papel_dinamico", "") { &dados.din_nome } else { "" }));
    // seções como no Ajustes do macOS 26: Papéis de Parede Dinâmicos, Suas Fotos, os Aerials por categoria, Mac e Pastas
    let secs: Vec<Sec> = dados
        .secs
        .into_iter()
        .map(|s| {
            let items = s
                .items
                .into_iter()
                .map(|mut it| {
                    if s.traduzir || it.path.starts_with("*shuffle*") {
                        it.label = tr(&it.label);
                    }
                    it
                })
                .collect();
            Sec { title: s.title, folder: s.folder, items: Rc::new(items) }
        })
        .collect();
    use crate::wallpaper_grid::{Grid, GAP, HEAD, LABEL};
    for s in secs {
        let per_row = 4usize;
        let sec_key = s.folder.clone().unwrap_or_else(|| s.title.clone());
        let open = OPEN_SECS.get().contains(&sec_key);
        let count = if open { s.items.len() } else { s.items.len().min(per_row) };
        let (items, title, folder, cur2, sd3) = (s.items.clone(), s.title.clone(), s.folder.clone(), cur.clone(), slide_dir.clone());
        let dyn_atual = setting("papel_dinamico", "");
        let mut grid = custom(0.0, move |c, rr| unsafe {
            let title_x = if folder.is_some() {
                c.br.SetColor(&c.text);
                let _ = simbolo::draw(&c.rt, "folder", rf(rr.left + 2.0, rr.top + 4.0, rr.left + 18.0, rr.top + 20.0), &c.br.cast().unwrap());
                rr.left + 24.0
            } else {
                rr.left + 2.0
            };
            if folder.is_some() {
                crate::text_raw(c, &title, rf(title_x, rr.top, rr.right - 210.0, rr.top + 24.0), &c.bold, c.text);
            } else {
                text(c, &title, rf(title_x, rr.top, rr.right - 160.0, rr.top + 24.0), &c.bold, c.text);
            }
            let _ = comum::cjk::alinhar(&c.body, DWRITE_TEXT_ALIGNMENT_TRAILING);
            let mut right_edge = rr.right;
            if items.len() > 4 {
                let show_txt = if open { tr("Mostrar Menos") } else { cf!(tr("Mostrar Todas (%d)"), items.len() as i32) };
                let sw_ = crate::text_width(&show_txt, &c.body);
                crate::text_raw(c, &show_txt, rf(right_edge - sw_ - 8.0, rr.top, right_edge, rr.top + 24.0), &c.body, c.text2);
                right_edge -= sw_ + 18.0;
            }
            if folder.is_some() {
                let rem_w = crate::text_width("Remover", &c.body);
                text(c, "Remover", rf(right_edge - rem_w - 8.0, rr.top, right_edge, rr.top + 24.0), &c.body, c.text2);
            }
            let _ = comum::cjk::alinhar(&c.body, DWRITE_TEXT_ALIGNMENT_LEADING);
            let (_, sh) = crate::client_dip();
            let top = rr.top + HEAD;
            let layout = Grid::new(rr.right - rr.left);
            let (per, tw, th) = (layout.columns, layout.width, layout.height);
            for (i, it) in items.iter().take(count).enumerate() {
                let x = rr.left + (i % per) as f32 * (tw + GAP);
                let y = top + (i / per) as f32 * (th + LABEL + GAP);
                if y + th + LABEL < -20.0 || y > sh + 20.0 {
                    continue;
                }
                let t = rf(x, y, x + tw, y + th);
                fill_rr(c, t, 6.0, if c.dark { col(1.0, 1.0, 1.0, 0.06) } else { col(0.0, 0.0, 0.0, 0.05) });
                if it.path == "*adicionar*" {
                    draw_add_photo_tile(c, t, &it.label);
                    continue;
                }
                if let Some(dir) = it.path.strip_prefix("*dinamico*") {
                    // projeto do Wallpaper Engine / Lively: a prévia dele (o 1º quadro, se for GIF)
                    if let Some(b) = it.collage.first().and_then(|f| bitmap_from_file(f, 256)) {
                        draw_cover(c, &b, t, 6.0);
                    }
                    if dyn_atual.replace('/', "\\").trim_end_matches('\\').eq_ignore_ascii_case(dir.replace('/', "\\").trim_end_matches('\\')) {
                        stroke_rr(c, inflate(t, 2.5), 8.0, c.accent, 2.5);
                    }
                    crate::text_raw(c, &it.label, rf(t.left, t.bottom + 3.0, t.right, t.bottom + LABEL), &c.note_center, c.text);
                    continue;
                }
                if let Some(sdir) = it.path.strip_prefix("*shuffle*") {
                    draw_collage(c, &it.collage, t, 6.0, 192);
                    if sd3.as_deref().map(|d| d.eq_ignore_ascii_case(sdir)).unwrap_or(false) {
                        stroke_rr(c, inflate(t, 2.5), 8.0, c.accent, 2.5);
                    }
                    crate::text_raw(c, &it.label, rf(t.left, t.bottom + 3.0, t.right, t.bottom + LABEL), &c.note_center, c.text);
                    continue;
                }
                if let Some(b) = bitmap_from_file(&it.path, 256) {
                    draw_cover(c, &b, t, 6.0);
                }
                if sd3.is_none() && (it.path.eq_ignore_ascii_case(&cur2) || it.dark.as_deref().map(|d| d.eq_ignore_ascii_case(&cur2)).unwrap_or(false)) {
                    stroke_rr(c, inflate(t, 2.5), 8.0, c.accent, 2.5);
                }
                if it.dark.is_some() {
                    // selo de dinâmico como no macOS: círculo meio cheio no canto de baixo à esquerda
                    let (bx, by) = (t.left + 11.0, t.bottom - 11.0);
                    fill_ellipse(c, pt(bx, by), 7.5, col(0.0, 0.0, 0.0, 0.45));
                    stroke_rr(c, rf(bx - 5.0, by - 5.0, bx + 5.0, by + 5.0), 5.0, col(1.0, 1.0, 1.0, 0.95), 1.2);
                    fill_rr(c, rf(bx - 5.0, by - 5.0, bx, by + 5.0), 2.5, col(1.0, 1.0, 1.0, 0.95));
                }
                crate::text_raw(c, &it.label, rf(t.left, t.bottom + 3.0, t.right, t.bottom + LABEL), &c.note_center, c.text);
            }
        });
        grid.height_for_width = Some(Rc::new(move |width| Grid::new(width).total_height(count)));
        let (items, folder) = (s.items.clone(), s.folder.clone());
        let grid = on_click_at(grid, move |p, rr| {
            if p.y < rr.top + HEAD {
                let mut right_edge = rr.right;
                if items.len() > 4 {
                    let show_txt = if OPEN_SECS.get().contains(&sec_key) { tr("Mostrar Menos") } else { cf!(tr("Mostrar Todas (%d)"), items.len() as i32) };
                    let sw_ = crate::text_width(&show_txt, &crate::body_font()) + 12.0;
                    if p.x >= right_edge - sw_ && p.x <= right_edge {
                        let o = OPEN_SECS.get();
                        if !o.remove(&sec_key) {
                            o.insert(sec_key.clone());
                        }
                        rebuild();
                        return;
                    }
                    right_edge -= sw_ + 6.0;
                }
                if let Some(ref dir) = folder {
                    let rem_w = crate::text_width("Remover", &crate::body_font()) + 12.0;
                    if p.x >= right_edge - rem_w && p.x <= right_edge {
                        if let Some(d) = dir.strip_prefix("*dinamica*") {
                            let v: Vec<String> = pastas_dinamicas().into_iter().filter(|x| !x.eq_ignore_ascii_case(d)).collect();
                            grava_pastas_dinamicas(&v);
                            invalidar_fundo();
                        } else {
                            remove_slide_folder(dir);
                        }
                        rebuild();
                        return;
                    }
                }
                return;
            }
            let layout = Grid::new(rr.right - rr.left);
            let Some(i) = layout.item_at(p.x - rr.left, p.y - rr.top, count) else { return };
            if items[i].path == "*adicionar*" {
                let x = rr.left + (i % layout.columns) as f32 * (layout.width + GAP);
                let y = rr.top + HEAD + (i / layout.columns) as f32 * (layout.height + LABEL + GAP);
                add_photo_menu(rf(x, y, x + layout.width, y + layout.height));
                return;
            }
            if let Some(sdir) = items[i].path.strip_prefix("*shuffle*") {
                start_slideshow(sdir);
                rebuild();
                return;
            }
            if let Some(dir) = items[i].path.strip_prefix("*dinamico*") {
                set_setting("papel_dinamico", dir);
                rebuild();
                return;
            }
            sem_dinamico();
            let it = &items[i];
            if let Some(d) = &it.dark {
                let claro = sys::theme_is_light();
                sys::set_wallpaper(if claro { &it.path } else { d });
                set_setting("fundo_dinamico", &format!("{}|{}", it.path, d));
                set_setting("fundo_dyn_tema", if claro { "1" } else { "0" });
            } else {
                sys::set_wallpaper(&it.path);
            }
            rebuild();
        });
        p.groups.push(Group { rows: vec![grid], boxed: false, ..Default::default() });
    }
    p
}

// ================= Notificações
pub fn notificacoes() -> Page {
    let mut p = Page::default();
    const KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\PushNotifications";
    p.groups.push(g0(vec![toggle("Permitir notificações", || {
        let (mut v, mut cb) = (1u32, 4u32);
        let k = wz(KEY);
        unsafe {
            let _ = RegGetValueW(HKEY_CURRENT_USER, pc(&k), w!("ToastEnabled"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut c_void), Some(&mut cb));
        }
        v != 0
    }, |on| {
        let v = on as u32;
        let k = wz(KEY);
        unsafe {
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, pc(&k), w!("ToastEnabled"), REG_DWORD.0, Some(&v as *const u32 as *const c_void), 4);
        }
    }, "Desligado, os aplicativos não mostram avisos (pode ser preciso reiniciar a sessão).")]));
    p.groups.extend(crate::w_notif::grupos()); // cada app, tela bloqueada, sons e dicas do Windows
    // banners e Central de Notificações do WacOS (notificacoes.cpp)
    let dur = def(slider("Tempo do banner na tela", 2.0, 30.0, || num_setting("notif_duracao", 5.0), set_num("notif_duracao"), "2 s", "30 s"), 5.0);
    p.groups.push(g(vec![
        flag("Banners do Mac", "banners_mac", "1", "Os avisos dos aplicativos aparecem no canto de cima, no visual do Mac."),
        dur,
        flag("Calendário na Central de Notificações", "central_calendario", "1", ""),
        flag("Relógio na Central de Notificações", "central_relogio", "1", ""),
    ], "Central de Notificações", ""));
    p
}

// ================= Som
static SOUND_TAB: Global<i32> = Global::new(0);
pub fn som() -> Page {
    let mut p = Page::default();
    p.groups.push(crate::w_mac::efeitos_sonoros()); // som de alerta, volume, som ao ligar, sons da interface
    const PASSO_PADRAO: f32 = 100.0 / 16.0;
    let mut passo = slider(
        &tr_pick("Passo das teclas de volume", "Volume key step"),
        1.0,
        f32::from(ajustes::VOLUME_PASSO_MAX),
        || ajustes::volume_passo(&setting(ajustes::VOLUME_PASSO, "")).map_or(PASSO_PADRAO, f32::from),
        set_num(ajustes::VOLUME_PASSO),
        "",
        "",
    );
    passo.height = 65.0;
    passo.slider_readout = Some(Rc::new(|valor| {
        if valor == PASSO_PADRAO { tr("Padrão") } else { format!("{}%", valor.round()) }
    }));
    let restaurar = button(
        &tr_pick("Passo padrão (6,25%)", "Default step (6.25%)"),
        "Usar o Padrão",
        || {
            set_setting(ajustes::VOLUME_PASSO, "0");
            rebuild();
        },
        "",
    );
    p.groups.push(g(vec![passo, restaurar], "", &tr_pick(
        "O passo personalizado vale para as teclas de volume e para a rolagem sobre o ícone Som.",
        "A custom step applies to the volume keys and scrolling over the Sound icon.",
    )));
    let tabs = custom(44.0, |c, rr| unsafe {
        let (w_, cx) = (160.0, (rr.left + rr.right) / 2.0);
        let seg = rf(cx - w_ / 2.0, rr.top + 10.0, cx + w_ / 2.0, rr.top + 34.0);
        fill_rr(c, seg, 6.0, if c.dark { col(1.0, 1.0, 1.0, 0.08) } else { col(0.0, 0.0, 0.0, 0.06) });
        let on = if *SOUND_TAB.get() == 0 { rf(seg.left + 2.0, seg.top + 2.0, cx - 1.0, seg.bottom - 2.0) } else { rf(cx + 1.0, seg.top + 2.0, seg.right - 2.0, seg.bottom - 2.0) };
        fill_rr(c, on, 5.0, if c.dark { col(1.0, 1.0, 1.0, 0.22) } else { col(1.0, 1.0, 1.0, 1.0) });
        text(c, "Saída", rf(seg.left, seg.top, cx, seg.bottom), &c.center, c.text);
        text(c, "Entrada", rf(cx, seg.top, seg.right, seg.bottom), &c.center, c.text);
    });
    let tabs = on_click_at(tabs, |p, rr| {
        *SOUND_TAB.get() = if p.x < (rr.left + rr.right) / 2.0 { 0 } else { 1 };
        rebuild();
    });
    let mut io = g(vec![tabs], "Saída e Entrada", "");
    let out = *SOUND_TAB.get() == 0;
    for d in sys::audio_devices(out) {
        let (id, name, isdef) = (d.id.clone(), d.name.clone(), d.is_default);
        let r = custom(34.0, move |c, rr| unsafe {
            let b = rf(rr.left + 6.0, rr.top + 2.0, rr.right - 6.0, rr.bottom - 2.0);
            if isdef {
                fill_rr(c, b, 5.0, c.accent);
            }
            text(c, &name, rf(b.left + 10.0, b.top, b.right - 10.0, b.bottom), &c.body, if isdef { col(1.0, 1.0, 1.0, 1.0) } else { c.text });
        });
        io.rows.push(on_click_at(r, move |_, _| {
            sys::set_default_audio(&id);
            rebuild();
        }));
    }
    if out {
        io.rows.push(slider("Volume de saída", 0.0, 1.0, sys::volume, sys::set_volume, &g1(0xE993), &g1(0xE995)));
        io.rows.push(toggle("Mudo", sys::muted, sys::set_muted, ""));
    } else if sys::input_volume() >= 0.0 {
        io.rows.push(slider("Volume de entrada", 0.0, 1.0, || sys::input_volume().max(0.0), sys::set_input_volume, &g1(0xE720), &g1(0xE720)));
    }
    p.groups.push(io);
    p.groups.push(crate::w_som::grupo()); // o Mixer de Volume do Windows
    p.groups.push(plain(buttons(vec![("Mais Ajustes de Som…", f0(|| open_uri("ms-settings:sound")))])));
    p
}

// ================= Foco, Tempo de Uso, Tela Bloqueada, Privacidade, Senha, Usuários, Contas, Jogos, iCloud
pub fn foco() -> Page {
    let mut p = Page::default();
    p.groups.push(plain(hero(0xE708, C_INDIGO, "Foco", "O Foco silencia notificações enquanto você trabalha. No Windows ele se chama Não Incomodar e Sessões de Foco.")));
    p.groups.push(g0(vec![uri("Não Incomodar", "ms-settings:notifications", 0xE708, C_INDIGO), uri("Sessões de Foco", "ms-clock:", 0xE916, C_INDIGO)]));
    p
}
pub fn tempo_uso() -> Page {
    crate::w_tempo::pagina()
}
pub fn tela_bloqueada() -> Page {
    crate::w_mac::tela_bloqueada() // o layout da Tela Bloqueada do macOS 27
}
pub fn privacidade() -> Page {
    crate::w_priv::pagina() // cada permissão com a lista de apps, como no Mac
}
pub fn senha() -> Page {
    let mut p = Page::default();
    p.groups.push(plain(hero(0xE928, C_PINK, "Windows Hello e Senha", "Digital, rosto, PIN e a senha de início de sessão.")));
    p.groups.push(g0(vec![uri("Opções de Início de Sessão", "ms-settings:signinoptions", 0xE928, C_PINK), uri("Configurar Digital", "ms-settings:signinoptions-launchfingerprintenrollment", 0xE928, C_PINK), uri("Configurar Rosto", "ms-settings:signinoptions-launchfaceenrollment", 0xE77B, C_GRAY)]));
    p
}
pub fn usuarios() -> Page {
    let mut p = Page::default();
    let inf = sys::about();
    let mut gr = g0(vec![]);
    for u in sys::local_users() {
        let tipo = crate::w_mac::tipo_conta(&u);
        let v = if u.eq_ignore_ascii_case(&inf.user) { format!("{} · {}", tr("Você"), tipo) } else { tipo };
        let mut r = value_s(&u, &v);
        r.literal_value = true;
        r.icon = 0xE77B;
        r.icon_color = C_GRAY;
        gr.rows.push(r);
    }
    if gr.rows.is_empty() {
        gr.rows.push(value_s(&inf.full_name, "Você"));
    }
    p.groups.push(gr);
    p.groups.push(plain(buttons(vec![("Adicionar Usuário…", f0(|| open_uri("ms-settings:otherusers")))])));
    p
}
pub fn contas_internet() -> Page {
    let mut p = Page::default();
    p.groups.push(g0(vec![uri("E-mail e Contas", "ms-settings:emailandaccounts", '@' as u16, C_BLUE), uri("Contas de Trabalho ou Escola", "ms-settings:workplace", 0xE821, C_GRAY)]));
    p
}
pub fn jogos() -> Page {
    crate::w_mac::jogos() // Game Center: Modo de Jogo, Barra de Jogo e capturas
}
pub fn nuvem() -> Page {
    let mut p = Page::default();
    p.groups.push(plain(hero(0xE753, C_CYAN, "OneDrive", "No Windows, a nuvem dos seus arquivos e fotos é o OneDrive.")));
    p.groups.push(g0(vec![uri("Backup do Windows", "ms-settings:backup", 0xE753, C_CYAN)]));
    p
}

// ================= Teclado, Mouse, Trackpad, Impressoras
// Captura de Tela: onde as capturas vão (issue #8). O app de captura guarda as opções em %APPDATA%\Shell\captura.txt
// (destino=0 Mesa, 1 Documentos, 2 Área de Transferência, 3 Imagens › Capturas de Tela (o padrão), 4 Outro Local)
fn captura_txt() -> std::path::PathBuf {
    data_path("captura.txt")
}
fn captura_linhas() -> Vec<String> {
    app2d::read_lines(&captura_txt()).into_iter().map(|l| l.trim_start_matches('\u{feff}').to_string()).filter(|l| !l.is_empty()).collect()
}
fn captura_valor(k: &str, d: &str) -> String {
    let k = format!("{k}=");
    captura_linhas().iter().find_map(|l| l.strip_prefix(&k).map(|v| v.to_string())).unwrap_or(d.to_string())
}
fn captura_gravar(dest: i32, outro: Option<&str>) {
    let mut v: Vec<String> = captura_linhas().into_iter().filter(|l| !l.starts_with("destino=") && !(outro.is_some() && l.starts_with("outro="))).collect();
    v.push(format!("destino={dest}"));
    if let Some(o) = outro {
        v.push(format!("outro={o}"));
    }
    let p = captura_txt();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    app2d::write_lines(&p, &v);
}
fn escolher_pasta_captura() -> Option<String> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let o = d.GetOptions().unwrap_or_default();
        let _ = d.SetOptions(o | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
        let t = wz(&tr("Salvar Capturas de Tela em"));
        let _ = d.SetTitle(pc(&t));
        d.Show(window()).ok()?;
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = from_w(p.as_wide());
        CoTaskMemFree(Some(p.0 as *const c_void));
        Some(s)
    }
}
pub fn teclado() -> Page {
    let mut p = Page::default();
    {
        // ordem do menu: Mesa, Documentos, Imagens › Capturas de Tela, Área de Transferência, Outro Local
        const K_DEST: [i32; 5] = [0, 1, 3, 2, 4];
        let outro = captura_valor("outro", "");
        let outro_nome = if outro.is_empty() { tr("Outro Local…") } else { std::path::Path::new(&outro).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or(outro.clone()) };
        p.groups.push(g(vec![
            popup_v("Salvar em", vec!["Mesa".into(), "Documentos".into(), "Imagens › Capturas de Tela".into(), "Área de Transferência".into(), outro_nome], || {
                let d: i32 = captura_valor("destino", "3").trim().parse().unwrap_or(3);
                K_DEST.iter().position(|x| *x == d).unwrap_or(2) as i32
            }, |i| {
                let d = K_DEST[i.clamp(0, 4) as usize];
                if d == 4 {
                    match escolher_pasta_captura() {
                        Some(pasta) => captura_gravar(4, Some(&pasta)),
                        None => {
                            rebuild();
                            return;
                        }
                    }
                } else {
                    captura_gravar(d, None);
                }
                rebuild();
            }),
            note("Win+Shift+3 tela inteira, Win+Shift+4 região, Win+Shift+5 a barra de Captura de Tela (com as mesmas opções em Opções). Segure Ctrl para copiar em vez de salvar."),
            flag1("Usar a Captura de Tela do WacOS", "captura_mac", "1"),
            note("Desligado, Win+Shift+S, Win+Shift+3, 4 e 5 voltam para a ferramenta de captura do Windows."),
        ], "Capturas de Tela", ""));
    }
    p.groups.push(g0(vec![
        slider("Repetição de tecla", 0.0, 31.0, || sys::key_repeat() as f32, |v| sys::set_key_repeat(v.round() as i32), "Lenta", "Rápida"),
        slider("Atraso até repetir", 0.0, 3.0, || (3 - sys::key_delay()) as f32, |v| sys::set_key_delay(3 - v.round() as i32), "Longo", "Curto"),
    ]));
    p.groups.extend(crate::w_hora::grupo_teclado()); // fontes de entrada e digitação
    p.groups.push(crate::w_subst::grupo());
    p.groups.push(g0(vec![uri("Ditado", "ms-settings:speech", 0xE720, C_GRAY)]));
    p.groups.push(g(vec![
        flag1("Atalhos do Mac para apps", "atalhos_mac", "1"),
        flag("Alt+Tab: seletor de apps do Mac", "seletor_mac", "1", ""),
        // pedido do usuário (11/12/2026): com mais de uma tela, o seletor pode ficar preso na tela principal
        flag("Alt+Tab: seletor só na tela principal", "seletor_tela_principal", "0", "Ligado, o seletor abre sempre no meio da tela principal, mesmo com o ponteiro em outra tela. Desligado, abre na tela onde está o ponteiro, como sempre."),
        flag("Alt+Tab: seletor do Mac também em jogos", "seletor_jogo", "1", "Desligado, com um jogo na frente o Alt+Tab usa o seletor do Windows."),
        // GitLab #12: Alt+` passa pelas janelas do app da frente, como o Cmd+` do Mac
        flag("Alt+`: alternar entre as janelas do app", "alternar_janelas_app", "1", "Alt+Shift+` volta para a janela anterior. Janelas minimizadas ficam de fora."),
        popup("Win+H", &["Ocultar o app", "Digitação por voz do Windows"], || (setting("atalho_win_h", "ocultar") == "voz") as i32, |i| set_setting("atalho_win_h", if i == 1 { "voz" } else { "ocultar" })),
        note("Win+Q encerra o app, Win+H oculta o app e Win+W fecha a janela, como Command no Mac. Desligado, esses atalhos voltam ao Windows."),
    ], "Atalhos", ""));
    // pedido do Discord (JovanPlayzz): o histórico da área de transferência no Win+V, no visual do Spotlight
    p.groups.push(g(vec![
        flag1("Win+V abre o histórico do WacOS", "historico_copiar", "1"),
        note("Guarda os textos e as imagens que você copia (até 100) e mostra no Win+V, no visual do Spotlight. Enter cola no app da frente, Ctrl+Enter só copia e Del apaga. Desligar apaga o histórico."),
    ], "Histórico da Área de Transferência", ""));
    // issue #568: qualquer tecla para o Launchpad, o Spotlight e os outros recursos (pedido de 02/12/2026)
    {
        let mut rows = vec![popup("Tecla Windows sozinha", &["Launchpad", "Spotlight", "Mission Control", "Siri", "Assistente da Ilha", "Central de Controle", "Central de Notificações", "Nada", "Menu Iniciar do Windows"], || {
            if setting("tecla_windows_launchpad", "1") == "0" {
                return 8;
            }
            match setting("tecla_win_sozinha", "launchpad").as_str() {
                "spotlight" => 1,
                "mission" => 2,
                "siri" => 3,
                "ilha_ia" => 4,
                "central" => 5,
                "notificacoes" => 6,
                "nada" => 7,
                _ => 0,
            }
        }, |i| {
            set_setting("tecla_windows_launchpad", if i == 8 { "0" } else { "1" });
            if i < 8 {
                set_setting("tecla_win_sozinha", ["launchpad", "spotlight", "mission", "siri", "ilha_ia", "central", "notificacoes", "nada"][i.clamp(0, 7) as usize]);
            }
        })];
        for (i, (id, nome, padrao)) in ATALHOS.iter().enumerate() {
            let atual = setting(&format!("atalho_{id}"), "");
            let texto = if atual.is_empty() || atalho_reservado(&atual) { padrao.to_string() } else { atalho_nome(&atual) };
            let _ = i;
            rows.push(button(nome, &texto, move || grava_atalho(id), ""));
        }
        rows.push(button("Atalhos de Teclado", "Restaurar Padrões", || {
            for (id, _, _) in ATALHOS.iter() {
                set_setting(&format!("atalho_{id}"), "");
            }
            set_setting("tecla_win_sozinha", "launchpad");
            set_setting("tecla_windows_launchpad", "1");
            rebuild();
        }, ""));
        rows.push(note("Clique num atalho e aperte as teclas novas (Esc cancela). O atalho escolhido vale antes dos atalhos fixos do WacOS e dos apps."));
        p.groups.push(g(rows, "Atalhos de Teclado", ""));
    }
    // atalhos próprios (opcional): abrir, comando, trazer app, encaixar janela, modo escuro e mídia
    p.groups.push(g(linhas_proprias(), &tr_pick("Atalhos Próprios", "Custom Shortcuts"), ""));
    // PR #339: mapeamento do teclado ao estilo Mac
    p.groups.push(g(vec![
        flag1("Trocar Alt e Ctrl esquerdos", "trocar_alt_ctrl_esquerdos", "0"),
        flag1("Atalhos de Espaço do Mac", "atalhos_espaco_mac", "0"),
        note("Alt esquerdo + Espaço abre o Spotlight. Ctrl esquerdo + Espaço alterna o idioma de entrada."),
        flag1("Evitar conflitos com outros mapeadores", "parar_mapeamentos_externos", "0"),
        note("Encerra o Keyboard Manager do PowerToys enquanto o mapeamento do WacOS está ativo e o reinicia automaticamente ao desligar esta opção ou fechar o WacOS. Saia dos scripts do AutoHotkey antes de usar o mapeamento do WacOS."),
    ], "Mapeamento do Teclado", ""));
    p
}
/// issue #568: as ações com atalho próprio (a mesma lista e ordem do shell/src/teclas.rs) e o atalho fixo de cada uma
const ATALHOS: [(&str, &str, &str); 14] = [
    ("launchpad", "Launchpad", "Win"),
    ("spotlight", "Spotlight", "Win+Espaço"),
    ("mission", "Mission Control", "Win+Tab"),
    ("siri", "Siri", "Win+S"),
    ("ilha_ia", "Assistente da Ilha", "Win+J"),
    ("central", "Central de Controle", "Win+A"),
    ("notificacoes", "Central de Notificações", "Win+N"),
    ("ajustes", "Ajustes do Sistema", "Win+I"),
    ("finder", "Finder", "Win+E"),
    ("mesa", "Mostrar a Mesa", "Win+D"),
    ("captura", "Captura de Tela", "Win+Shift+5"),
    ("monitor", "Monitor de Atividade", "Ctrl+Shift+Esc"),
    ("bloquear", "Bloquear Tela", "Ctrl+Win+Q"),
    ("estante", "Estante", "Nenhum"),
];
/// "ctrl+win+75" → "Ctrl+Win+K" (o nome da tecla vem do Windows, no idioma do teclado)
fn atalho_nome(s: &str) -> String {
    let mut out = String::new();
    for p in s.split('+') {
        match p {
            "ctrl" => out += "Ctrl+",
            "alt" => out += "Alt+",
            "shift" => out += "Shift+",
            "win" => out += "Win+",
            n => {
                let vk: u32 = n.parse().unwrap_or(0);
                out += &tecla_nome(vk);
            }
        }
    }
    out
}
fn tecla_nome(vk: u32) -> String {
    use comum::windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyNameTextW, MapVirtualKeyW, MAPVK_VK_TO_VSC};
    unsafe {
        let sc = MapVirtualKeyW(vk, MAPVK_VK_TO_VSC);
        // setas, Insert/Delete/Home/End/PgUp/PgDn e a barra do teclado numérico são "estendidas"
        let ext = [0x21u32, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2D, 0x2E, 0x6F].contains(&vk);
        let mut b = [0u16; 64];
        let n = GetKeyNameTextW(((sc << 16) | if ext { 1 << 24 } else { 0 }) as i32, &mut b);
        if n > 0 {
            from_w(&b[..n as usize])
        } else {
            format!("#{vk}")
        }
    }
}
static GRAVANDO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static GRAVA_MODS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static GRAVADO: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// enquanto grava, este gancho (o mais novo, então o primeiro a ver as teclas) come tudo: nem o shell nem o Windows
/// abrem nada com as teclas apertadas
unsafe extern "system" fn grava_hook(code: i32, w_: WPARAM, l: LPARAM) -> LRESULT {
    use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
    use std::sync::atomic::Ordering;
    if code == HC_ACTION as i32 && GRAVANDO.load(Ordering::Relaxed) {
        let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
        let vk = k.vkCode;
        let down = w_.0 == WM_KEYDOWN as usize || w_.0 == WM_SYSKEYDOWN as usize;
        let bit = match VIRTUAL_KEY(vk as u16) {
            VK_LCONTROL | VK_RCONTROL | VK_CONTROL => 1,
            VK_LMENU | VK_RMENU | VK_MENU => 2,
            VK_LSHIFT | VK_RSHIFT | VK_SHIFT => 4,
            VK_LWIN | VK_RWIN => 8,
            _ => 0,
        };
        if bit != 0 {
            let m = GRAVA_MODS.load(Ordering::Relaxed);
            GRAVA_MODS.store(if down { m | bit } else { m & !bit }, Ordering::Relaxed);
        } else if down {
            let m = GRAVA_MODS.load(Ordering::Relaxed);
            if vk != VK_ESCAPE.0 as u32 || m != 0 {
                let mut s = String::new();
                for (b, n) in [(1u8, "ctrl"), (2, "alt"), (4, "shift"), (8, "win")] {
                    if m & b != 0 {
                        s += n;
                        s += "+";
                    }
                }
                s += &vk.to_string();
                *GRAVADO.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
            }
            GRAVANDO.store(false, Ordering::Relaxed);
        }
        return LRESULT(1);
    }
    CallNextHookEx(None, code, w_, l)
}
/// issue #568: grava o próximo atalho apertado para a ação (Esc cancela; 15 s sem nada, desiste)
fn atalho_reservado(s: &str) -> bool {
    s == "win+76"
}
fn grava_atalho(id: &str) {
    if let Some(s) = grava_teclas() {
        tira_repetido(&s, None);
        set_setting(&format!("atalho_{id}"), &s);
    }
    rebuild();
}
/// o mesmo atalho noutra ação (fixa ou própria) sai de lá; `fica` é o atalho próprio que está sendo gravado
fn tira_repetido(s: &str, fica: Option<usize>) {
    for (outro, _, _) in ATALHOS.iter() {
        if setting(&format!("atalho_{outro}"), "") == s {
            set_setting(&format!("atalho_{outro}"), "");
        }
    }
    let l = proprios();
    let n = l.len();
    let l: Vec<ap::Atalho> = l.into_iter().enumerate().filter(|(i, a)| Some(*i) == fica || a.teclas != s).map(|(_, a)| a).collect();
    if l.len() != n {
        set_setting(ap::CHAVE, &ap::gravar(&l));
    }
}
/// a próxima combinação apertada ("ctrl+win+75"); None se cancelou (Esc) ou passou 15 s
fn grava_teclas() -> Option<String> {
    use std::sync::atomic::Ordering;
    unsafe {
        *GRAVADO.lock().unwrap_or_else(|e| e.into_inner()) = None;
        GRAVA_MODS.store(0, Ordering::Relaxed);
        GRAVANDO.store(true, Ordering::Relaxed);
        let hi = comum::windows::Win32::System::LibraryLoader::GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        let Ok(hk) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(grava_hook), hi, 0) else {
            GRAVANDO.store(false, Ordering::Relaxed);
            return None;
        };
        // o aviso: uma janelinha centrada sobre os Ajustes
        let mut wr = RECT::default();
        let _ = GetWindowRect(window(), &mut wr);
        let (ww, wh) = (420, 64);
        let t = wz(&format!("{}\n{}", tr("Aperte o novo atalho…"), tr("Esc cancela")));
        let aviso = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("STATIC"), pc(&t), WS_POPUP | WS_BORDER | WS_VISIBLE | WINDOW_STYLE(1), (wr.left + wr.right - ww) / 2, (wr.top + wr.bottom - wh) / 2, ww, wh, window(), None, hi, None).unwrap_or_default();
        let t0 = GetTickCount();
        let mut m = MSG::default();
        while GRAVANDO.load(Ordering::Relaxed) && GetTickCount().wrapping_sub(t0) < 15000 {
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        GRAVANDO.store(false, Ordering::Relaxed);
        let _ = UnhookWindowsHookEx(hk);
        if !aviso.0.is_null() {
            let _ = DestroyWindow(aviso);
        }
    }
    let novo = GRAVADO.lock().unwrap_or_else(|e| e.into_inner()).take();
    if novo.as_deref().is_some_and(atalho_reservado) {
        app2d::message_box(&tr("Win+L é reservado para bloquear o Windows. Escolha outro atalho."), &tr("Atalho reservado"), MB_OK | MB_ICONWARNING);
        return None;
    }
    novo
}
// ================= Atalhos próprios (comum::atalhos_proprios): opcionais, a lista começa vazia
fn proprios() -> Vec<ap::Atalho> {
    ap::ler(&setting(ap::CHAVE, ""))
}
fn grava_proprios(l: &[ap::Atalho]) {
    set_setting(ap::CHAVE, &ap::gravar(l));
    rebuild();
}
/// pede o alvo (caminho, endereço ou comando) e chama `ok` com ele
fn pede_alvo(tipo: ap::Tipo, atual: &str, ok: Rc<dyn Fn(String)>) {
    let msg = match tipo {
        ap::Tipo::Comando => tr_pick("O comando roda escondido no Prompt de Comando (cmd /c), na pasta do usuário.", "The command runs hidden in Command Prompt (cmd /c), in your user folder."),
        ap::Tipo::Alternar => tr_pick("O caminho do .exe do app. Se ele já estiver aberto, a janela vem para a frente; senão, ele abre.", "The app's .exe path. If it is already open, its window comes to the front; otherwise it launches."),
        _ => tr_pick("O caminho de um app, arquivo ou pasta, ou um endereço (https://...).", "The path of an app, file or folder, or a web address (https://...)."),
    };
    crate::ask_text(&tipo.nome(), &msg, &tr_pick("OK", "OK"), false, Rc::new(move |t: String| {
        let t = t.trim().to_string();
        if !t.is_empty() {
            ok(t);
        }
    }), atual);
}
/// novo atalho próprio: grava as teclas e, se o tipo precisar, pede o alvo
fn novo_proprio(tipo: ap::Tipo) {
    if proprios().len() >= ap::MAX {
        return;
    }
    let Some(k) = grava_teclas() else {
        rebuild();
        return;
    };
    let salva = move |alvo: String| {
        tira_repetido(&k, None);
        let mut l = proprios();
        l.push(ap::Atalho { teclas: k.clone(), tipo, alvo });
        grava_proprios(&l);
    };
    if tipo.usa_alvo() {
        pede_alvo(tipo, "", Rc::new(salva));
    } else {
        salva(String::new());
    }
}
fn linhas_proprias() -> Vec<Row> {
    let nomes: Vec<String> = ap::TIPOS.iter().map(|t| t.nome()).collect();
    let mut opts = nomes.clone();
    opts.push(tr_pick("Trocar teclas\u{2026}", "Change keys\u{2026}"));
    opts.push(tr_pick("Remover atalho", "Remove shortcut"));
    let mut rows: Vec<Row> = proprios()
        .into_iter()
        .map(|at| {
            let (kg, ks) = (at.teclas.clone(), at.teclas.clone());
            let mut r = popup_v(
                &atalho_nome(&at.teclas),
                opts.clone(),
                move || proprios().iter().find(|a| a.teclas == kg).and_then(|a| ap::TIPOS.iter().position(|t| *t == a.tipo)).map(|i| i as i32).unwrap_or(0),
                move |i| {
                    let l = proprios();
                    let Some(pos) = l.iter().position(|a| a.teclas == ks) else { return };
                    let i = i.max(0) as usize;
                    match ap::TIPOS.get(i).copied() {
                        Some(t) if t.usa_alvo() => {
                            let atual = if l[pos].tipo.usa_alvo() { l[pos].alvo.clone() } else { String::new() };
                            let k = ks.clone();
                            pede_alvo(t, &atual, Rc::new(move |alvo: String| {
                                let mut l = proprios();
                                if let Some(a) = l.iter_mut().find(|a| a.teclas == k) {
                                    a.tipo = t;
                                    a.alvo = alvo;
                                }
                                grava_proprios(&l);
                            }));
                        }
                        Some(t) => {
                            let mut l = l;
                            l[pos].tipo = t;
                            l[pos].alvo.clear();
                            grava_proprios(&l);
                        }
                        None if i == ap::TIPOS.len() => {
                            if let Some(novo) = grava_teclas() {
                                tira_repetido(&novo, Some(pos));
                                let mut l = proprios();
                                if let Some(a) = l.iter_mut().find(|a| a.teclas == ks) {
                                    a.teclas = novo;
                                }
                                grava_proprios(&l);
                            } else {
                                rebuild();
                            }
                        }
                        None => {
                            let mut l = l;
                            l.remove(pos);
                            grava_proprios(&l);
                        }
                    }
                },
            );
            if at.tipo.usa_alvo() {
                r.detail = at.alvo.clone();
            }
            r
        })
        .collect();
    let mut novos = vec![tr_pick("Escolher a ação\u{2026}", "Choose an action\u{2026}")];
    novos.extend(nomes);
    rows.push(popup_v(&tr_pick("Novo atalho", "New shortcut"), novos, || 0, |i| {
        if i > 0 {
            if let Some(t) = ap::TIPOS.get(i as usize - 1).copied() {
                novo_proprio(t);
            }
        }
    }));
    rows.push(note(&tr_pick(
        "Escolha a ação e aperte as teclas (Esc cancela). As ações de janela valem para a janela da frente. Um atalho fixo do WacOS com as mesmas teclas sai de lá.",
        "Choose an action, then press the keys (Esc cancels). Window actions apply to the front window. A built-in WacOS shortcut with the same keys is cleared.",
    )));
    rows
}
pub fn trackpad() -> Page {
    let mut p = Page::default();
    p.groups.push(g0(vec![uri("Toque e Gestos", "ms-settings:devices-touchpad", 0xEFA5, C_GRAY)]));
    // pedido do Discord: três dedos trocam de app direto, sem a tela do Alt+Tab (shell/src/gestos.rs); desligado por padrão
    let mut tres = flag1("Três dedos como no Mac", "gesto_tres_dedos", "0");
    tres.detail = "Deslizar três dedos para os lados troca de app sem abrir a tela do Windows; para cima abre o Mission Control e para baixo o Exposé do app. Enquanto estiver ligado, o gesto de três dedos do Windows fica desligado (volta ao desligar).".into();
    // opt-in: deslize 1:1 entre Espaços (4 dedos) e apps (3 dedos) em shell/src/espaco_slide.rs; desligado por padrão
    let mut slide = flag1("Deslizar entre Espaços e apps com o gesto", "espaco_slide", "0");
    slide.detail = "O gesto de quatro dedos para os lados desliza entre os Espaços acompanhando os dedos, e o de três dedos (com \"Três dedos como no Mac\") desliza entre os apps. Desligado, a troca é instantânea como antes.".into();
    p.groups.push(g(vec![
        tres,
        slide,
        flag(
            "Pinça com quatro dedos (experimental)", "gestos_pinca", "0",
            "Junte o polegar e mais três dedos para abrir o Launchpad. Afaste-os para mostrar a mesa. Faça o gesto inverso para voltar.",
        ),
        toggle(
            &tr_pick("Alternar apps no Exposé", "Swipe between apps in App Exposé"),
            || setting("gestos_expose_apps", "0") == "1",
            |on| set_setting("gestos_expose_apps", if on { "1" } else { "0" }),
            &tr_pick(
                "No Exposé, deslize três dedos para os lados para alternar entre apps no monitor sob o cursor. Requer gestos de três dedos do WacOS.",
                "In App Exposé, swipe left or right with three fingers to cycle through apps on the display under the pointer. Requires WacOS three-finger gestures.",
            ),
        ),
        toggle(
            &tr_pick("Gestos 1:1 no trackpad para o Mission Control", "1:1 touchpad gestures for Mission Control"),
            || setting("gestos_trackpad", "0") == "1",
            |on| set_setting("gestos_trackpad", if on { "1" } else { "0" }),
            &tr_pick("Deslizar para cima acompanha os dedos; funciona apenas em trackpads de precisão.", "Swipe up follows your fingers; works on Windows Precision Touchpads."),
        ),
        popup_v(
            &tr_pick("Dedos para deslizar", "Swipe fingers"),
            vec![tr_pick("3 dedos", "3 fingers"), tr_pick("4 dedos", "4 fingers")],
            || (setting("gestos_dedos", "3") == "4") as i32,
            |i| set_setting("gestos_dedos", if i == 1 { "4" } else { "3" }),
        ),
        popup_v(
            &tr_pick("Deslizar para baixo", "Swipe down action"),
            vec![tr_pick("Exposé do App", "App Exposé"), tr_pick("Mostrar a Mesa", "Show Desktop"), tr_pick("Nada", "Off")],
            || match setting("gestos_baixo", "janelas").as_str() {
                "mesa" => 1,
                "nada" => 2,
                _ => 0,
            },
            |i| set_setting("gestos_baixo", ["janelas", "mesa", "nada"][i.clamp(0, 2) as usize]),
        ),
    ], "Gestos", ""));
    p
}
// ================= Experimental: o que ainda está em teste, num lugar só (pedido do usuário, 23/11/2026)
pub fn experimental() -> Page {
    let mut p = Page::default();
    p.groups.push(plain(hero(0xE945, C_ORANGE, "Experimental", "Recursos que ainda estão em teste. Podem mudar ou ter falhas: ligue para experimentar e conte o que achou no GitLab do WacOS.")));
    // the glass with Apple's measured recipe and the controls that stretch (comum::liquido `receita`, comum::elastico)
    let mut maca = toggle(
        &tr_pick("Apple Liquid Glass", "Apple Liquid Glass"),
        || setting("vidro_apple", "0") == "1",
        |v| {
            set_setting("vidro_apple", if v { "1" } else { "0" });
            comum::liquido::recarregar();
            rebuild();
        },
        &tr_pick(
            "Vidro feito a partir de medidas publicadas do vidro da Apple: a curva na borda, as cores e o fio de luz. Os botões da janela e os controles de vidro esticam quando puxados e voltam quicando.",
            "Glass built from published measurements of Apple's: how it bends at the edge, its colors and its glint. Window buttons and glass controls stretch when you pull them and snap back.",
        ),
    );
    maca.enabled = setting("liquid_glass", "0") == "1" && setting("reduzir_transparencia", "0") != "1";
    p.groups.push(g(vec![maca], "Liquid Glass", ""));
    // a barra de título do Mac nos programas do Windows (WacOSWindow.dll): ligada por padrão; desligar reinicia o Shell
    let tit = toggle("Barra de título do Mac em todos os apps", || setting("janelas_mac", "1") != "0", |v| {
        set_setting("janelas_mac", if v { "1" } else { "0" });
        if let Some(sh) = shell_msg_window() {
            unsafe {
                let _ = PostMessageW(sh, reg_msg("ShellReiniciar"), WPARAM(0), LPARAM(0));
            }
        }
    }, "Os programas do Windows ganham a barra de título e os três botões do Mac. Ao mudar, o WacOS reinicia (os apps continuam abertos).");
    let propria = flag1("Botões do Mac nos apps com barra própria", "barra_mac_propria", "0");
    let mut propria = propria;
    propria.detail = "Edge, Chrome, Figma, Discord, VS Code e outros apps que desenham a própria barra ganham os botões do Mac no lugar dos do Windows. Vale para as janelas abertas depois de mudar.".into();
    // pedido no Discord (Tymari): os três botões no canto direito, na ordem do Windows. A DLL relê o ajustes.txt sozinha
    let mut direita = flag1("Botões da janela à direita", "semaforos_direita", "0");
    direita.detail = "Para quem vem do Windows: minimizar, ampliar e fechar ficam no canto direito da barra de título, com o fechar na ponta. Não vale nos apps com barra própria.".into();
    // pedido no Discord (IggY): escolher os apps que ficam sem os botões do Mac (janelas-excluidas.txt)
    // os cantos pelo próprio DWM (comum::cantos_dwm): liga pedindo o UAC para instalar o ajudante; recusado, volta
    let cantos = toggle("Cantos do Mac em todos os apps", || setting("cantos_dwm", "0") == "1", |v| {
        set_setting("cantos_dwm", if v { "1" } else { "0" });
        if v && !comum::cantos_dwm::instalar_se_preciso() {
            set_setting("cantos_dwm", "0");
        }
        rebuild();
    }, "O Windows arredonda os cantos de todas as janelas com o raio do tema, inclusive no Chrome e nos apps Electron, com a borda e a sombra acompanhando. Pede permissão de administrador uma vez.");
    // 10/12: as maximizadas também arredondadas (o ajudante tira o teste do DWM que zera o raio delas); só com os cantos ligados
    let mut maxi = flag1("Arredondar também as janelas maximizadas", "cantos_maximizada", "1");
    maxi.detail = "Como no Mac, a janela que ocupa a tela toda continua com os cantos arredondados.".into();
    let integrada = flag(
        &tr_pick("Semáforos integrados à esquerda", "Integrated traffic lights on the left"),
        "barra_integrada",
        "0",
        &tr_pick(
            "Reserva espaço para os botões à esquerda nas barras padrão. Apps com barra própria mantêm os controles originais. Reabra as janelas para aplicar.",
            "Reserves space for the buttons on the left of standard title bars. Apps with custom title bars keep their original controls. Reopen windows to apply.",
        ),
    );
    // os controles do Windows dentro dos apps (botões, abas, campos, listas...) no visual do Mac: a WacOSWindow.dll relê
    // o ajustes.txt sozinha e troca o desenho na hora, sem reabrir os apps
    let controles = toggle("Controles do Mac dentro dos apps", || setting("controles_mac", "1") != "0", |v| {
        set_setting("controles_mac", if v { "1" } else { "0" });
    }, "Botões, caixas de seleção, abas, menus suspensos, campos, listas e barras dos programas do Windows ficam como no Mac, no tema e na cor de destaque escolhidos. Ao desligar, os apps voltam ao desenho do Windows na hora.");
    let mut linhas = vec![tit, propria, direita, integrada, controles, cantos];
    if setting("cantos_dwm", "0") == "1" {
        linhas.push(maxi);
    }
    linhas.push(crate::excluidas::linha());
    linhas.push(link("Compatibilidade por app", || push_page("Compatibilidade por app", crate::excluidas::compatibility), 0xE8BB, C_GRAY));
    p.groups.push(g(linhas, "Janelas", ""));
    // o Configurações do Windows trazido para cá (w_*.rs): os links ms-settings: e a janela dele viram este Ajustes
    let mut no_lugar = flag1("Abrir este Ajustes no lugar das Configurações do Windows", "ajustes_no_lugar_windows", "1");
    no_lugar.detail = "Os links para as Configurações do Windows (de apps, do Spotlight, do menu da área de trabalho) abrem a página equivalente daqui. O que só o Windows muda continua abrindo nele pelo botão \"Abrir no Windows…\".".into();
    p.groups.push(g(vec![no_lugar], "Configurações do Windows", ""));
    p.groups.push(crate::w_mac::janelas_windows_mac());
    let shell_win = toggle("Abrir no lugar da área de trabalho do Windows", crate::paginas::shell_do_windows, |on| {
        crate::paginas::set_shell_do_windows(on);
        rebuild();
    }, "O WacOS abre já no login, sem a área de trabalho do Windows piscar antes. Vale no próximo login.");
    // issue #159: esconde o nome do Windows no Sobre deste Mac (Ajustes e a janela "Sobre Este Mac")
    let sem_win = toggle(
        "Ocultar menções ao Windows",
        || setting("ocultar_windows", "0") == "1",
        |v| {
            set_setting("ocultar_windows", if v { "1" } else { "0" });
            rebuild();
        },
        "Tira a versão e a compilação do Windows do Sobre. Reabra a janela \"Sobre Este Mac\" para ver a mudança.",
    );
    p.groups.push(g(vec![shell_win, sem_win], "Sistema", ""));
    // neve: flocos na barra de menus e um monte na borda do Dock que o ponteiro empurra; para com jogo ou tela cheia
    let neve = popup("Efeito de neve", &["Desligada", "Na barra de menus e no Dock", "Só na barra de menus", "Só no Dock"], || match setting("neve", "0").as_str() {
        "1" => 1,
        "barra" => 2,
        "dock" => 3,
        _ => 0,
    }, |i| set_setting("neve", match i {
        1 => "1",
        2 => "barra",
        3 => "dock",
        _ => "0",
    }));
    p.groups.push(g(vec![neve], "Efeitos", "Flocos caem pela barra de menus e um monte de neve fica na borda do Dock: passe o ponteiro para empurrá-lo. Para sozinho com um jogo ou um app em tela cheia."));
    // build-63: a tela de bloqueio e de login do Mac (AuthUX), EXPERIMENTAL e desligada por padrão. Só aparece com a pasta
    // tools\authux do pacote; ligar roda o instalar.ps1 dela como administrador (com as proteções do AuthUX), desligar o
    // desinstalar.ps1, que devolve a tela do Windows
    let pasta_authux = {
        let b = crate::paginas::bin_dir();
        let raiz = b.rsplit_once('\\').map(|x| x.0.to_string()).unwrap_or(b);
        format!("{raiz}\\tools\\authux")
    };
    if std::path::Path::new(&format!("{pasta_authux}\\instalar.ps1")).exists() {
        let pa = pasta_authux.clone();
        let lock = toggle(
            "Tela de bloqueio e de login do Mac (AuthUX)",
            authux_instalado,
            move |on| {
                if on {
                    // dois avisos antes de ativar (pedido do usuário): pode dar problema no login, e como desfazer
                    let aviso1 = format!(
                        "{}\n\n{}\n\n{}",
                        tr("ATENÇÃO: isto é experimental e pode dar problema na tela de login do Windows (tela preta, login travado, não aparecer a senha). Use por sua conta e risco."),
                        tr("Só funciona no Windows 11 24H2/25H2 (64 bits); uma atualização grande do Windows pode quebrar. Se o PC usa BitLocker, tenha a chave de recuperação à mão antes."),
                        atalhos_authux()
                    );
                    if app2d::message_box(&aviso1, &tr("Tela de bloqueio do Mac (experimental)"), MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2) != IDOK {
                        rebuild();
                        return;
                    }
                    let aviso2 = tr("Último aviso: a tela de bloqueio e de login do Windows será trocada pela do Mac. Se algo der errado, você pode ficar sem conseguir entrar até usar um dos atalhos de saída. O Windows vai pedir permissão de administrador e um ponto de restauração é criado antes. Instalar mesmo assim?");
                    if app2d::message_box(&aviso2, &tr("Instalar a tela de bloqueio do Mac?"), MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2) != IDOK {
                        rebuild();
                        return;
                    }
                } else if app2d::message_box(&tr("A tela de bloqueio e de login do Windows volta. O Windows pede permissão de administrador."), &tr("Voltar à tela do Windows?"), MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2) != IDOK {
                    rebuild();
                    return;
                }
                let script = format!("{pa}\\{}", if on { "instalar.ps1" } else { "desinstalar.ps1" });
                // issue #543: o instalador recusava a versão do Windows (código 2) e a janela fechava sem dizer o porquê.
                // Agora o código de saída é lido e, se não for 0, o fim do C:\AuthUX-backup\install.log aparece num aviso
                std::thread::spawn(move || unsafe {
                    use comum::windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
                    use comum::windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
                    let args = wz(&format!("-NoProfile -ExecutionPolicy Bypass -File \"{script}\""));
                    let mut sei = SHELLEXECUTEINFOW { cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOCLOSEPROCESS, lpVerb: w!("runas"), lpFile: w!("powershell.exe"), lpParameters: pc(&args), nShow: SW_SHOWNORMAL.0, ..Default::default() };
                    if ShellExecuteExW(&mut sei).is_err() || sei.hProcess.is_invalid() {
                        return; // UAC recusado: nada mudou
                    }
                    WaitForSingleObject(sei.hProcess, INFINITE);
                    let mut code = 0u32;
                    let _ = GetExitCodeProcess(sei.hProcess, &mut code);
                    let _ = CloseHandle(sei.hProcess);
                    if code == 0 {
                        return;
                    }
                    let log = std::fs::read("C:\\AuthUX-backup\\install.log").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
                    let fim: Vec<&str> = log.lines().rev().take(8).collect();
                    let fim = fim.into_iter().rev().collect::<Vec<_>>().join("\n");
                    let txt = format!("{} {code}\n\n{fim}", tr("A tela de bloqueio do Mac não foi instalada (nada foi mudado). Código de saída:"));
                    let t = wz(&txt);
                    let c = wz(&tr("Tela de bloqueio do Mac"));
                    MessageBoxW(None, pc(&t), pc(&c), MB_OK | MB_ICONWARNING | MB_TOPMOST);
                });
            },
            "Experimental. Troca a tela de bloqueio e de login do Windows pela do Mac. Precisa de administrador e só funciona nas versões do Windows testadas.",
        );
        // as saídas sempre à vista, para lembrar como desativar
        // crédito aos autores do AuthUX (GPL-3.0), pedido do usuário
        // o fundo da tela de bloqueio do Mac: o AuthUX lê C:\Windows\Web\Screen\macOS\personalizado.jpg (sem ele, o
        // papel do tema). A pasta é do Windows: cada troca pede administrador
        let fundo = vec![
            button("Fundo da tela de bloqueio", "Escolher Imagem…", || {
                if let Some(f) = app2d::pick_file(false, &[("Imagens", "*.jpg;*.jpeg;*.png;*.bmp;*.webp")], None, None) {
                    papel_bloqueio(Some(f));
                }
            }, "A imagem aparece na tela de bloqueio e de login do Mac (AuthUX). O Windows pede permissão de administrador."),
            button("Usar o papel de parede da mesa", "Usar", || {
                let mut b = [0u16; 520];
                unsafe {
                    let _ = SystemParametersInfoW(SPI_GETDESKWALLPAPER, b.len() as u32, Some(b.as_mut_ptr() as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
                }
                let f = from_w(&b);
                if !f.is_empty() && std::path::Path::new(&f).exists() {
                    papel_bloqueio(Some(f));
                }
            }, ""),
            button("Voltar ao fundo padrão", "Usar o Padrão", || papel_bloqueio(None), ""),
        ];
        p.groups.push(g(vec![lock, note(&atalhos_authux()), note(&tr("Feita sobre o AuthUX, projeto de código aberto da World Windows Federation e seus contribuidores (GPL-3.0), baseado no ConsoleLogon. O código-fonte vem junto de cada versão do WacOS no GitLab."))], "Tela de Bloqueio", ""));
        p.groups.push(g(fundo, "", ""));
    }
    // BETA-TEST (27/11/2026): trocar entre o WacOS do C++ e a edição em Rust (WacOSTroca.exe). Aqui é a edição em Rust:
    // a opção aparece ligada, e desligá-la volta para o C++ (só se o C++ estiver instalado)
    let cpp = format!("{}\\Programs\\WacOS\\bin\\WacOSShell.exe", std::env::var("LOCALAPPDATA").unwrap_or_default());
    if !comum::edicao::UNICA && std::path::Path::new(&cpp).exists() {  // na edição única não há outra para onde voltar
        let beta = toggle(
            "Usar a edição em Rust",
            || true,
            |on| {
                if on {
                    return;
                }
                let r = app2d::message_box(
                    &tr("O WacOS em Rust vai fechar e o WacOS de sempre abre no lugar dele, com os mesmos ajustes. Ele também passa a abrir no login."),
                    &tr("Voltar para o WacOS de sempre?"),
                    MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2,
                );
                if r != IDOK {
                    rebuild();
                    return;
                }
                let troca = format!("{}\\WacOSTroca.exe", crate::paginas::bin_dir());
                let _ = std::process::Command::new(&troca).arg("--para-cpp").spawn();
            },
            "Versão nova do WacOS, reescrita em Rust: mais leve e em teste. Desligue para voltar ao WacOS de sempre. Se ela não abrir direito, ou fechar sozinha duas vezes em 10 minutos, o WacOS de sempre volta sozinho.",
        );
        let mut linhas = vec![beta];
        let ultima = std::fs::read_to_string(std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("Shell").join("beta.txt")).unwrap_or_default();
        if let Some(m) = ultima.lines().find_map(|l| l.strip_prefix("ultima_volta=")).filter(|m| !m.is_empty() && *m != "pedido do usuário") {
            linhas.push(note(&format!("{} {}.", tr("Da última vez, o WacOS voltou sozinho para a versão de sempre:"), tr(m))));
        }
        p.groups.push(g(linhas, "BETA-TEST", ""));
    }
    p
}

// ================= a barra lateral
static ITEMS: Global<Vec<SideItem>> = Global::new(Vec::new());
pub fn sidebar_items() -> &'static mut Vec<SideItem> {
    let items = ITEMS.get();
    if !items.is_empty() {
        return items;
    }
    let battery = sys::has_battery().is_some();
    let it = |name: &str, glyph: u16, color: u32, b: fn() -> Page, group: i32, kw: &str, id: &str| SideItem { name: name.into(), glyph, color, build: Rc::new(b), group, keywords: kw.into(), id: id.into() };
    *items = vec![
        it("Wi\u{2011}Fi", 0xE701, C_BLUE, wifi, 0, "wifi rede sem fio internet", "wifi"),
        it("Bluetooth", 0xE702, C_BLUE, bluetooth, 0, "fone mouse teclado dispositivos", "bluetooth"),
        it("Rede", 0xE774, C_BLUE, rede, 0, "ethernet internet ip firewall vpn proxy", "rede"),
        it(if battery { "Bateria" } else { "Energia" }, if battery { 0xE83F } else { 0xE945 }, C_GREEN, energia, 0, "energia bateria repouso suspender modo desempenho", "energia"),
        it("Geral", 0xE713, C_GRAY, geral, 1, "sobre atualização armazenamento data hora idioma início aplicativos apps instalados desinstalar windows update fuso horário região formato", "geral"),
        it("Acessibilidade", 0xE776, C_BLUE, acessibilidade, 1, "narrador lupa legendas teclado de toque touch keyboard", "acessibilidade"),
        it("Aparência", 1, 0x1C1C1E, aparencia, 1, "tema escuro claro destaque cor", "aparencia"),
        it("Mesa e Dock", 0xE7F4, 0x1C1C1E, mesa_dock, 1, "dock tamanho ampliação ocultar janelas área de trabalho espaços workspaces animações", "dock"),
        it("Telas", 0xE706, C_BLUE, telas, 1, "monitor brilho resolução escala night shift luz noturna hdr rotação orientação display", "telas"),
        it("Central de Controle", 0xE9E9, C_GRAY, central_controle, 1, "barra de menus relógio ícones microfone câmera teclado de toque touch keyboard", "central"),
        it("Ilha Dinâmica", 0xE7F4, 0x1C1C1E, ilha_dinamica, 1, "notch ilha dinâmica música timer copiado estante", "ilha"),
        it("Apple Intelligence e Siri", 0xE720, C_PURPLE, inteligencia, 1, "copilot fala voz assistente", "inteligencia"),
        it("Spotlight", 0xE721, C_GRAY, spotlight, 1, "pesquisa busca índice atalhos palavra-chave keyword shortcuts", "spotlight"),
        it("Imagem de Fundo", 0xE771, C_TEAL, fundo, 1, "papel de parede wallpaper", "fundo"),
        it("Protetor de Tela", 0xE8B9, C_CYAN, protetor, 1, "proteção de tela", "protetor"),
        it("Notificações", 0xEA8F, C_RED, notificacoes, 2, "avisos alertas notificações dos apps tela bloqueada dicas", "notificacoes"),
        it("Som", 0xE767, C_PINK, som, 2, "volume saída entrada alto-falante microfone mixer volume por app passo teclas volume key step", "som"),
        it("Foco", 0xE708, C_INDIGO, foco, 2, "não incomodar", "foco"),
        it("Tempo de Uso", 0xE916, C_INDIGO, tempo_uso, 2, "família limites", "tempo"),
        it("Tela Bloqueada", 0xE72E, 0x1C1C1E, tela_bloqueada, 3, "bloqueio senha protetor", "bloqueio"),
        it("Privacidade e Segurança", 0xE8D7, C_BLUE, privacidade, 3, "localização câmera microfone permissões segurança contatos calendário fotos documentos anúncios publicidade diagnóstico", "privacidade"),
        it("Touch ID e Senha", 0xE928, C_PINK, senha, 3, "windows hello digital pin senha", "senha"),
        it("Usuários e Grupos", 0xE716, C_BLUE, usuarios, 3, "contas usuários", "usuarios"),
        it("Game Center", 0xE7FC, C_GREEN, jogos, 4, "jogos xbox", "jogos"),
        it("iCloud", 0xE753, C_CYAN, nuvem, 4, "onedrive nuvem backup", "nuvem"),
        it("Contas de Internet", '@' as u16, C_BLUE, contas_internet, 4, "email e-mail contas", "contas"),
        it("Teclado", 0xE765, C_GRAY, teclado, 5, "repetição teclas digitação fontes de entrada idioma do teclado layout correção ortográfica sugestões teclado de toque touch keyboard substituições de texto atalho text replacement", "teclado"),
        it("Mouse", 0xE962, C_GRAY, crate::mouse::page, 5, "rastreamento clique rolagem", "mouse"),
        it("Trackpad", 0xEFA5, C_GRAY, trackpad, 5, "touchpad gestos", "trackpad"),
        it("Impressoras e Scanners", 0xE749, C_GRAY, crate::impressoras::page, 5, "imprimir scanner", "impressoras"),
        it("Experimental", 0xE945, C_ORANGE, experimental, 6, "experimental teste beta barra de título botões shell login", "experimental"),
        it("Conta Apple", 0xE77B, C_GRAY, conta, 9, "conta usuário perfil", "conta"),
    ];
    items
}
/// SF Symbol usado no Ajustes do Sequoia para cada item (nome do .svg em icones\simbolos)
pub fn symbol_for(label: &str) -> String {
    const M: &[(&str, &str)] = &[
        ("Wi\u{2011}Fi", "wifi"), ("Rede", "globe"), ("Energia", "bolt.fill"), ("Bateria", "battery.100percent"),
        ("Geral", "gearshape.fill"), ("Experimental", "sparkles"), ("Acessibilidade", "accessibility"), ("Aparência", "circle.lefthalf.filled"),
        ("Apple Intelligence e Siri", "apple.intelligence"), ("Siri", "apple.intelligence"), ("Assistente e Fala", "apple.intelligence"), ("Central de Controle", "switch.2"),
        ("Ilha Dinâmica", "menubar.dock.rectangle"), ("Mostrar o uso do microfone e da câmera", "microphone.fill"),
        ("Mesa e Dock", "dock.rectangle"), ("Telas", "sun.max.fill"), ("Protetor de Tela", "photo.on.rectangle.angled"),
        ("Spotlight", "magnifyingglass"), ("Imagem de Fundo", "camera.macro"), ("Notificações", "bell.badge.fill"),
        ("Som", "speaker.wave.3.fill"), ("Foco", "moon.fill"), ("Tempo de Uso", "hourglass"), ("Tela Bloqueada", "lock.fill"),
        ("Privacidade e Segurança", "hand.raised.fill"), ("Touch ID e Senha", "touchid"), ("Windows Hello e Senha", "touchid"),
        ("Usuários e Grupos", "person.2.fill"), ("Contas de Internet", "at"), ("Game Center", "gamecontroller.fill"),
        ("iCloud", "icloud.fill"), ("OneDrive", "icloud.fill"), ("Teclado", "keyboard.fill"), ("Mouse", "computermouse.fill"),
        ("Trackpad", "rectangle.and.hand.point.up.left.fill"), ("Impressoras e Scanners", "printer.fill"),
        ("Sobre", "desktopcomputer"), ("Atualização de Software", "gear.badge"), ("Armazenamento", "internaldrive.fill"),
        ("Compartilhamento por Proximidade", "airplay.audio"), ("Itens de Início", "list.bullet"), ("Idioma e Região", "globe"),
        ("Data e Hora", "calendar.badge.clock"), ("Compartilhamento", "square.and.arrow.up.fill"),
        ("Histórico de Arquivos", "clock.arrow.trianglehead.counterclockwise.rotate.90"), ("Transferir ou Redefinir", "arrow.counterclockwise"),
        ("Narrador", "person.wave.2.fill"), ("Lupa", "plus.magnifyingglass"), ("Tela", "display"), ("Tamanho do Texto", "textformat.size"),
        ("Filtros de Cor", "camera.filters"), ("Áudio", "speaker.wave.2.fill"), ("Legendas", "captions.bubble.fill"),
        ("Controle por Voz", "microphone.fill"), ("Ponteiro do Mouse", "cursorarrow.rays"),
        ("Transparência e Efeitos", "sparkles"), ("Copilot", "apple.intelligence"), ("Fala", "microphone.fill"),
        ("Spotlight ", "magnifyingglass"), ("Ícones dos aplicativos", "square.grid.2x2.fill"), ("Relógio", "clock.arrow.trianglehead.counterclockwise.rotate.90"),
        ("Firewall", "shield.lefthalf.filled"), ("VPN", "network"), ("Proxies", "network"),
        ("Informações Pessoais", "person.fill"), ("Início de Sessão e Segurança", "lock.shield.fill"), ("E-mail e Contas", "at"),
        ("Família", "person.2.fill"), ("Backup do Windows (OneDrive)", "icloud.fill"), ("Backup do Windows", "icloud.fill"),
        ("Serviços de Localização", "location.fill"), ("Câmera", "camera.fill"), ("Microfone", "microphone.fill"),
        ("Contatos", "person.crop.circle"), ("Calendários", "calendar"), ("Fotos", "photo.fill"), ("Arquivos e Pastas", "folder.fill"),
        ("Acesso Total ao Disco", "externaldrive.fill"), ("Análise e Melhorias", "chart.bar.fill"), ("Publicidade", "megaphone.fill"),
        ("Segurança do Windows", "lock.shield.fill"), ("Encontrar Meu Dispositivo", "location.circle.fill"),
        ("Opções de Início de Sessão", "touchid"), ("Configurar Digital", "touchid"), ("Configurar Rosto", "faceid"),
        ("Imagem e Mensagem da Tela de Bloqueio", "lock.rectangle.fill"), ("Notificações por Aplicativo", "bell.badge.fill"),
        ("Não Incomodar", "moon.fill"), ("Sessões de Foco", "timer"), ("Família e Limites", "hourglass"),
        ("Histórico de Atividades", "clock.arrow.trianglehead.counterclockwise.rotate.90"),
        ("Contas de Trabalho ou Escola", "briefcase.fill"), ("Barra de Jogo", "gamecontroller.fill"), ("Capturas", "record.circle.fill"),
        ("Modo de Jogo", "bolt.fill"), ("Fontes de Entrada", "keyboard.fill"), ("Ditado", "microphone.fill"), ("Digitação", "keyboard"),
        ("Toque e Gestos", "rectangle.and.hand.point.up.left.fill"), ("Teclado de Toque do Windows", "keyboard.fill"),
        // vindos do Configurações do Windows (w_*.rs)
        ("Aplicativos", "square.grid.2x2.fill"), ("Aplicativos Instalados", "square.grid.2x2.fill"), ("Windows Update", "gear.badge"),
        ("Histórico de Atualizações", "clock.arrow.trianglehead.counterclockwise.rotate.90"), ("Notificações", "bell.badge.fill"),
        ("Informações da Conta", "person.crop.circle.fill"), ("Chamadas", "person.wave.2.fill"), ("Histórico de Chamadas", "clock.arrow.trianglehead.counterclockwise.rotate.90"),
        ("E-mail", "envelope.fill"), ("Mensagens", "note.text"), ("Rádios", "antenna.radiowaves.left.and.right"), ("Outros Dispositivos", "cable.connector"),
        ("Documentos", "folder.fill"), ("Vídeos", "play.fill"), ("Música", "music.note"), ("Gravação de Tela", "record.circle.fill"), ("Movimento", "location.circle.fill"),
    ];
    M.iter().find(|(k, _)| *k == label).map(|(_, v)| v.to_string()).unwrap_or_default()
}
/// --pagina=atualizacao (o aviso de versão nova do Shell): Geral > Atualização de Software
pub fn open_update_page() {
    push_page("Atualização de Software", atualizacao);
}
pub fn sidebar_index_for(id_or_uri: &str) -> i32 {
    let mut id = id_or_uri.to_string();
    // links ms-settings: e ids de subpáginas → o painel equivalente (o mapa inteiro está em w_mapa.rs)
    if let Some(lado) = crate::w_mapa::lado(&id) {
        id = lado.to_string();
    }
    sidebar_items().iter().position(|i| i.id == id).map(|x| x as i32).unwrap_or(-1)
}
#[allow(unused)]
fn _uso() {
    let _ = push;
}

/// o AuthUX está instalado: a tela de logon do Windows aponta para ele (HKLM ... LogonUX, DllPath)
fn authux_instalado() -> bool {
    use comum::windows::Win32::System::Registry::*;
    let mut b = [0u16; 520];
    let mut n = (b.len() * 2) as u32;
    let ok = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, w!("SOFTWARE\\Microsoft\\WindowsRuntime\\ActivatableClassId\\Windows.Internal.UI.Logon.Controller.LogonUX"), w!("DllPath"), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND, None, Some(b.as_mut_ptr() as *mut _), Some(&mut n)).is_ok()
    };
    ok && from_w(&b).to_lowercase().contains("authux")
}

/// como desativar o AuthUX (as saídas do pacote dele): no aviso de ativar e sempre embaixo da opção
fn atalhos_authux() -> String {
    [
        tr("Como desativar, se der problema:"),
        tr("• Na tela de bloqueio do Mac: Ctrl+Alt+Shift+W duas vezes seguidas volta a tela do Windows."),
        tr("• Se a tela ficar preta ou travada: espere 10 minutos, a tela do Windows volta sozinha (e o PC reinicia)."),
        tr("• Com o Windows funcionando: Menu Iniciar > AuthUX > Tela de logon padrão do Windows, ou desligue esta opção."),
        tr("• Sem conseguir entrar: Shift + Reiniciar na tela de login > Solução de problemas > Prompt de Comando > C:\\AuthUX-backup\\restaurar.cmd"),
    ]
    .join("\n")
}

/// troca o fundo da tela de bloqueio do Mac (AuthUX): copia a imagem para C:\Windows\Web\Screen\macOS\personalizado.jpg
/// (None = apaga, volta o papel do tema). Roda um script como administrador (a pasta é do Windows).
fn papel_bloqueio(src: Option<String>) {
    let dir = r"C:\Windows\Web\Screen\macOS";
    let corpo = match &src {
        Some(f) => format!(
            "New-Item -ItemType Directory -Force '{dir}' | Out-Null\r\nCopy-Item -LiteralPath '{}' '{dir}\\personalizado.jpg' -Force\r\nRemove-Item '{dir}\\personalizado.mp4' -Force -ErrorAction SilentlyContinue\r\n",
            f.replace('\'', "''")
        ),
        None => format!("Remove-Item '{dir}\\personalizado.jpg', '{dir}\\personalizado.mp4' -Force -ErrorAction SilentlyContinue\r\n"),
    };
    // O comando codificado evita um script temporario gravavel por outros processos.
    crate::w_comum::admin_ps(&corpo);
}
/// powershell como administrador numa thread à parte (issue #508): o ShellExecute "runas" só volta depois do UAC, e na
/// thread da janela o Ajustes ficava parado (sem responder) enquanto o pedido de administrador estava na tela
fn runas_powershell(args: String, mostrar: SHOW_WINDOW_CMD) {
    std::thread::spawn(move || unsafe {
        use comum::windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let a = wz(&args);
        let _ = comum::windows::Win32::UI::Shell::ShellExecuteW(None, w!("runas"), w!("powershell.exe"), pc(&a), None, mostrar);
        crate::rebuild(); // a opção mostra o estado novo
    });
}

/// Estilo do Launchpad (pedido do Discord, 07/12/2026): `launchpad_estilo` = auto | classico | painel. O
/// `launchpad_tela_cheia=1` do GitHub PR #62 vale como Clássico até a escolha; ao escolher, os dois ficam em acordo
/// (uma versão antiga do WacOS ainda lê o `launchpad_tela_cheia`)
fn estilo_launchpad() -> Row {
    let atual = || match setting("launchpad_estilo", "").trim() {
        "classico" => 1,
        "painel" => 2,
        "auto" => 0,
        _ if setting("launchpad_tela_cheia", "0") == "1" => 1,
        _ => 0,
    };
    let mut r = popup("Estilo do Launchpad", &["Automático", "Clássico em tela cheia", "Painel Apps"], atual, |i| {
        set_setting("launchpad_estilo", ["auto", "classico", "painel"][i.clamp(0, 2) as usize]);
        set_setting("launchpad_tela_cheia", if i == 1 { "1" } else { "0" });
    });
    r.detail = "Automático segue o tema: a grade em tela cheia no Sequoia e no Leopard, o painel Apps do Spotlight no Tahoe e no Golden Gate. O Painel Apps só existe no Tahoe e no Golden Gate; nos outros temas fica a grade.".into();
    r
}
/// "20", "20pt" ou "20 px", de 1 a 100
fn le_raio(s: &str) -> Option<i32> {
    s.trim().trim_end_matches(|c: char| c.is_ascii_alphabetic()).trim().parse::<i32>().ok().map(|v| v.clamp(1, 100))
}

#[cfg(test)]
mod testes_cantos {
    #[test]
    fn raio_digitado() {
        let v = ["20", " 8 px ", "15pt", "500", "0", "abc", ""].map(super::le_raio);
        assert_eq!(v, [Some(20), Some(8), Some(15), Some(100), Some(1), None, None]);
    }
}

#[cfg(test)]
mod shortcut_validation_tests {
    #[test]
    fn reserves_windows_lock_shortcut() {
        assert!(super::atalho_reservado("win+76"));
        assert!(!super::atalho_reservado("ctrl+win+76"));
        assert!(!super::atalho_reservado("win+75"));
    }
}

/// Ajustes > "Velocidade das animações" (animacoes_velocidade): 0,5× (mais lenta) a 2× (mais rápida), 1× = como sempre,
/// parando nas marcas 0,5 / 0,75 / 1 / 1,25 / 1,5 / 2. Vale para todas as animações do WacOS (as molas e as de tempo),
/// na hora; com Reduzir movimento as animações já não rodam. Substitui o anim_velocidade (% da duração) de antes
pub fn velocidade_animacoes() -> Row {
    const MARCAS: [f32; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
    let mut r = def(
        slider("Velocidade das animações", 0.5, 2.0, || comum::liquido::velocidade(), |v| {
            let m = MARCAS.iter().copied().min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs())).unwrap_or(1.0);
            set_setting("animacoes_velocidade", &format!("{m}"));
            comum::liquido::recarregar();
        }, "Mais lenta", "Mais rápida"),
        1.0,
    );
    r.slider_readout = Some(std::rc::Rc::new(|v: f32| format!("{}×", format!("{v:.2}").trim_end_matches('0').trim_end_matches('.').replace('.', if matches!(comum::idioma::code(), "en" | "ja" | "ko" | "zh" | "zh_tw") { "." } else { "," }))));
    r.enabled = setting("reduzir_movimento", "0") != "1";
    r
}
