//! WacOSShell (porte em Rust de src\shell): barra de menus, Dock e painéis no estilo do macOS. Em construção: ver PORTE.md.
#![windows_subsystem = "windows"]
#![allow(dead_code)]

mod abrir;
mod sf_baixar; // a SF-Pro.ttf (SF Symbols) para quem atualizou, baixada da Apple em segundo plano
mod bolha; // a dica e o aviso rápido do rust-glass em vidro (Animações líquidas)
mod previa; // prévia das janelas no Dock (issue #467)
mod ampliar;
mod alerta_bateria; // avisos de bateria nos níveis escolhidos (bateria_aviso1, bateria_aviso2, bateria_cheia)
mod bateria_barra; // o painel da Bateria na barra de menus
mod clima_barra; // o painel do Tempo na barra de menus (barra_clima=1)
mod foco_barra; // o menu do Foco na barra de menus (barra_foco)
mod wifi_barra; // o painel de Wi-Fi na barra de menus (Kind::Net)
mod win_painel; // a tecla Windows com um painel do Shell em foco
mod verde;
mod ajudante;
mod alertas;
mod desligar; // o Desligar do Windows (Alt+F4 na área de trabalho) no alerta do Mac (desligar_mac=1)
mod propriedades; // Propriedades do Windows -> Obter Informações do Finder (propriedades_mac=1)
mod paineis; // Cor e Fonte do Windows -> Painel de Cores e de Fontes do Mac (cores_mac=1, fontes_mac=1)
mod espelhar; // o Espelhamento de Tela da Central (no lugar do Win+K do Windows)
mod projetar; // Win+P -> projetar no menu do Mac (projetar_mac=1)
mod winx; // Win+X -> o menu do Mac com os mesmos itens (winx_mac=1)
mod executar; // a Executar (Win+R) do Windows no visual do Mac (executar_mac=1)
mod sem_windows; // valores do registro do usuário que escondem telas do Windows (esconder_telas_windows, crash_mac)
mod falhas; // "X fechou inesperadamente." no lugar do "X parou de funcionar" (crash_mac)
mod emoji_ponte; // Win+. / Win+; para o nosso painel de emojis (por enquanto o do Windows)
mod apps;
mod atalhos;
mod bloqueio;
mod bloqueio_midia;
mod atualizacao;
mod configuracoes; // o nosso Ajustes no lugar das Configurações do Windows (ajustes_no_lugar_windows)
mod copiados; // histórico da área de transferência no Win+V (pedido do Discord), historico_copiar
mod dashboard;
mod desempenho; // medições de quadros, timers e CPU (diag_desempenho=1)
mod dica;
mod aviso_jogo; // o aviso "Modo Jogo ligado" no alto da tela
mod dialogs;
mod dock;
mod encaixe;
mod espaco_slide;
mod fixas; // a barra de menus, o Dock e a mesa voltam na hora se alguém minimizar tudo
mod espacos;
mod foto;
mod fotojanela;
mod genio;
mod genio_gpu;
mod gestos; // três dedos no touchpad (pedido do Discord), gesto_tres_dedos
mod icns; // .icns do macOS como ícone próprio do Dock
mod iconpicker;
mod ilha;
mod isla_bridge;
mod ilha_claude; // o uso e a atividade do Claude Code na Ilha (ajuste ilha_claude)
mod espectro; // o espectro da música para o visualizador da Ilha
mod spotify; // o volume do próprio Spotify pelo painel da Ilha (UI Automation)
mod assistente;
mod indice;
mod instalados;
mod janelas;
mod jogo;
mod jogos;
mod launchpad;
mod letra;
mod menubar;
mod menus;
mod mesa;
mod mesas;
mod memoria;
mod migrar;
mod missioncontrol;
mod mydockfinder;
mod mouse_atalhos;
mod notarapida;
mod prateleira;
mod notificacoes;
mod palco;
mod papel_din; // papel de parede dinâmico próprio: vídeo, GIF/WebP/APNG, HEIC do macOS, Wallpaper Engine e Lively
mod papel_din_formatos;
mod papel_din_motor;
mod palco_gpu;
mod pastas;
mod pilhas;
mod ponteiro;
mod principal;
mod progresso;
mod quicklook;
mod tray;
mod teclas; // atalhos de teclado escolhidos pelo usuário (issue #568)
mod anim;
mod backdrop;
mod barraicones;
mod barras;
mod boot;
mod brilho;
mod cantos;
mod cantos_tela; // cantos arredondados na tela (Discord), cantos_tela
mod central;
mod composicao;
mod leve;
mod ia_uso; // o uso do Claude Code e do Codex na barra de menus (barra_ia=1)
mod ia_painel; // o painel aberto pelo item de IA da barra de menus
mod neve; // a neve da barra de menus e do Dock (neve=1)
mod limites;
mod liquid;
mod revelar;
mod seletor;
mod sentinela;
mod shell;
mod sobre;
mod novidades; // "Novidades do WacOS" depois de atualizar
mod siri;
mod siri_ondas; // o efeito visual da Siri: as ondas do Siri do iOS 27 (siri_efeito=classico volta ao brilho da borda)
mod som;
mod sombras;
mod spot_cursor;
mod spotlight;
mod substituir; // Substituições de Texto do macOS (text_replacement=1)
mod tempo;
mod tempo_tela; // Tempo de Tela: mede o uso dos apps em segundo plano
mod ui;
mod vidro;
mod voz;
mod widgets;
mod semwin; // "chega de Windows": o gancho que passa as janelas do Windows ainda sem troca para os painéis do Mac
mod folha; // a folha do Mac genérica (controles e botões) dessas trocas
mod conflito_windows; // o conflito de nomes ao copiar/mover na pergunta do Finder
mod imprimir; // as janelas Imprimir do Windows na folha Imprimir do Mac (e --folha-imprimir para os nossos apps)
mod emoji; // o Visualizador de Caracteres do Mac (emojis e símbolos): crate::emoji::abrir()
mod emoji_dados;
mod menus_uia; // menus WinUI/XAML (o do Explorador do Windows 11) no menu do Mac
mod toast_resposta; // a resposta do banner entregue pelo toast do Windows (fora da tela)
mod abrir_com; // o "Abrir com" do Windows (OpenWith.exe) na folha Escolher Aplicativo

/// Pânico: com `panic = "abort"` o Shell some com 0xc0000409 e nada no log (#440). Antes de encerrar, grava a mensagem,
/// o lugar e a pilha em bin\panico.log (direto no disco: o shell.log é gravado por outra thread e não daria tempo).
fn instala_panico() {
    std::panic::set_hook(Box::new(|info| {
        use std::io::Write;
        let st = unsafe { comum::windows::Win32::System::SystemInformation::GetLocalTime() };
        let quando = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond);
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let pilha = std::backtrace::Backtrace::force_capture();
        let versao = std::env::current_exe().ok().and_then(|e| std::fs::read_to_string(e.with_file_name("versao.txt")).ok()).unwrap_or_default();
        // a base do .exe: no PC de quem relatou não há .pdb, e a pilha sai só em endereços (endereço - base = deslocamento)
        let base = unsafe { comum::windows::Win32::System::LibraryLoader::GetModuleHandleW(None).map(|m| m.0 as usize).unwrap_or(0) };
        let txt = format!("=== {quando} pânico na thread {thread}\n{info}\nversão: {}\nbase do WacOSShell.exe: {base:#x}\n{pilha}\n\n", versao.trim().replace('\n', " / "));
        if let Ok(exe) = std::env::current_exe() {
            let p = exe.with_file_name("panico.log");
            if std::fs::metadata(&p).map(|m| m.len() > 1024 * 1024).unwrap_or(false) {
                let _ = std::fs::remove_file(&p); // não cresce sem fim
            }
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
                let _ = f.write_all(txt.as_bytes());
                let _ = f.flush();
            }
        }
        shell::log_linha(&format!("PÂNICO: {info} (detalhes em panico.log)"));
    }));
}

fn main() {
    instala_panico();
    comum::sf_simbolos::set_log(|s| shell::log_linha(s));
    if let Some(p) = std::env::args().find_map(|a| a.strip_prefix("--folha-simbolos=").map(|s| s.to_string())) {
        std::process::exit(if comum::simbolo_vetor::folha(&p).is_ok() { 0 } else { 1 });
    }
    // só no PC de quem desenvolve: as impressões dos SF Symbols tiradas dos .svg locais (sf_impressoes.rs)
    if let Some(p) = std::env::args().find_map(|a| a.strip_prefix("--gerar-impressoes-sf=").map(|s| s.to_string())) {
        let (pasta, saida) = p.split_once('|').unwrap_or((&p, "sf_impressoes.rs"));
        let _ = std::fs::write(saida, comum::sf_simbolos::gerar_impressoes(std::path::Path::new(pasta)));
        std::process::exit(0);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(r) = ajudante::rodar(&args) {
        std::process::exit(r);
    }
    if let Some(r) = imprimir::ajudante(&args) {
        std::process::exit(r);
    }
    if let Some(q) = args.iter().find_map(|a| a.strip_prefix("--teste-indice=")) {
        indice::teste(q); // só lê o indice.db salvo
        return;
    }
    if let Some(q) = args.iter().find_map(|a| a.strip_prefix("--teste-ia=")) {
        shell::load_settings();
        std::process::exit(siri::teste_ia(q)); // três perguntas pela Ilha (tempos em %TEMP%\wacos-teste-ia.txt)
    }
    if let Some(m) = args.iter().find_map(|a| a.strip_prefix("--teste-falar=")) {
        std::process::exit(voz::teste_falar(m)); // fala uma frase com a voz da nuvem (resultado em %TEMP%\wacos-teste-falar.txt)
    }
    if let Some(w) = args.iter().find_map(|a| a.strip_prefix("--teste-ouvir=")) {
        std::process::exit(voz::teste_ouvir(w)); // transcreve um WAV pela cadeia (resultado em <wav>.txt)
    }
    if let Some(out) = args.iter().find_map(|a| a.strip_prefix("--teste-spotify=")) {
        std::process::exit(spotify::teste(out));
    }
    if let Some(out) = args.iter().find_map(|a| a.strip_prefix("--teste-configuracoes=")) {
        std::process::exit(configuracoes::teste(out)); // só lê a página do Configurações aberto (não fecha nada)
    }
    if args.iter().any(|a| a == "--papel-motor") {
        std::process::exit(papel_din::motor_processo(&args)); // o tocador do papel dinâmico, à parte do Shell
    }
    if args.iter().any(|a| a == "--papel-heic") {
        std::process::exit(papel_din::heic_processo(&args));
    }
    if let Some(arq) = args.iter().find_map(|a| a.strip_prefix("--teste-papel=")) {
        // toca um papel dinâmico numa janela fora da tela e confere animação, captura do vidro, pausa e memória
        let saida = args.iter().find_map(|a| a.strip_prefix("--saida=")).map(|s| s.to_string()).unwrap_or_else(|| format!("{}\\wacos-teste-papel", std::env::var("TEMP").unwrap_or_else(|_| ".".into())));
        let _ = std::fs::create_dir_all(&saida);
        shell::log_abrir(&format!("{saida}\\teste.log"));
        std::process::exit(papel_din::teste(arq, &saida));
    }
    if let Some(out) = args.iter().find_map(|a| a.strip_prefix("--foto=")) {
        let codigo = match foto::rodar(out, &args) {
            Ok(()) => 0,
            Err(e) => {
                let _ = std::fs::write(format!("{out}.erro.txt"), format!("{e:?}"));
                1
            }
        };
        // 18/12/2026: o modo foto caía na saída (ntdll, 0xc000000d, sempre depois do PNG gravado; visto também em
        // builds sem o Espelhamento de Tela) e o WacOS de verdade mostrava "WacOSShell quit unexpectedly". O PNG já
        // está no disco: sai sem o desmonte das DLLs (D2D/DirectWrite/WinRT e as threads de fontes ainda vivas), onde
        // a falha acontece
        unsafe {
            use comum::windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
            let _ = TerminateProcess(GetCurrentProcess(), codigo);
        }
        std::process::exit(codigo as i32);
    }
    if args.iter().any(|a| a == "--previa-bloqueio") {
        // a tela de bloqueio ao vivo, sem bloquear nem sair da sessão (Esc fecha); roda ao lado do Shell aberto
        use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use comum::windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let hi: comum::windows::Win32::Foundation::HINSTANCE = GetModuleHandleW(None).map(|m| comum::windows::Win32::Foundation::HINSTANCE(m.0)).unwrap_or_default();
            shell::set_inst(hi);
            // log próprio: o shell.log é do Shell aberto
            shell::log_abrir(&format!("{}\\wacos-previa-bloqueio.log", std::env::var("TEMP").unwrap_or_else(|_| ".".into())));
            if !ui::init() {
                log!("prévia: erro no Direct2D/DirectWrite");
                std::process::exit(1);
            }
            shell::load_settings();
            let r = bloqueio::previa(hi);
            log!("prévia: fim ({r})");
            std::process::exit(r);
        }
    }
    // o Shell de verdade (barras, ganchos, janelas); os módulos que faltam portar estão em pendente.rs (sem efeito)
    tempo_tela::iniciar();
    semwin::agendar();
    sf_baixar::iniciar();
    std::process::exit(principal::rodar(&args));
}

/// sai do Shell (devolve a barra do Windows)
pub fn quit(motivo: &str) {
    principal::quit(motivo);
}
/// reaplica a área de trabalho (o que a barra e o Dock reservam)
pub fn apply_work_area() {
    principal::apply_work_area();
}
