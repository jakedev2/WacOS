//! O que o Chrome, o Firefox e o Safari do macOS têm e o Safari do WacOS ganhou de uma vez:
//!
//! - Arquivo > Capturar a Página Inteira (o DevTools tira a página toda, não só o que está na tela);
//! - Visualizar > Aumentar/Diminuir o Texto (só o texto, sem mexer no zoom da página);
//! - Editar > Colar e Combinar Estilo (cola só o texto);
//! - Janela > Legendas ao Vivo (as do Windows 11, para qualquer som);
//! - Economia de memória: as abas de fundo paradas há N minutos são suspensas (TrySuspend) e as de fundo pedem pouca
//!   memória ao motor (MemoryUsageTargetLevel); voltam sozinhas ao serem mostradas;
//! - Janela > Abas Tocando Som e Pausar Toda a Mídia; Picture in Picture automático ao sair de uma aba com vídeo;
//! - painéis de vidro: o Código QR da página (Compartilhar), o Resumo da página (as frases que mais dizem, calculado
//!   aqui, sem mandar a página para nenhum serviço) e o Gerenciador de Tarefas do navegador (memória de cada processo
//!   do motor, com Encerrar Processo).

use comum::app2d::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use comum::windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, PROCESS_VM_READ};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::windows::core::Interface;
use comum::*;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;

use crate::texto::t;
use crate::{a, dados, web};

// ------------------------------------------------------------------ a página inteira
pub fn capturar_pagina() {
    let tb = a().cur();
    if tb.inicio {
        return;
    }
    let Some(wv) = tb.wv.clone() else { return };
    let nome: String = if tb.titulo.is_empty() { dados::dominio(&tb.url) } else { tb.titulo.clone() }.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '-' } else { c }).take(80).collect();
    web::cdp_resposta(&wv, "Page.captureScreenshot", r#"{"format":"png","captureBeyondViewport":true,"fromSurface":true}"#, move |r| {
        let png = serde_json::from_str::<serde_json::Value>(&r).ok().and_then(|v| v.get("data").and_then(|d| d.as_str()).and_then(crate::webapp::base64));
        let Some(png) = png else {
            message_box(&t("The page couldn't be captured."), "Safari", MB_OK | MB_ICONWARNING);
            return;
        };
        if let Some(f) = pick_file(true, &[("PNG", "*.png")], Some("png"), Some(&format!("{nome}.png"))) {
            let _ = std::fs::write(f, png);
        }
    });
}

// ------------------------------------------------------------------ texto maior / menor
/// a escala do texto da aba atual (1 = normal); passos de 10 %
pub fn texto(passo: i32) {
    let tb = a().cur();
    let Some(wv) = tb.wv.clone().filter(|_| !tb.inicio) else { return };
    let antes = if tb.escala_texto > 0.0 { tb.escala_texto } else { 1.0 };
    tb.escala_texto = if passo == 0 { 1.0 } else { (antes + passo as f64 * 0.1).clamp(0.5, 3.0) };
    let k = tb.escala_texto;
    let json = serde_json::json!({ "fontSizes": { "standard": (16.0 * k).round() as i64, "fixed": (13.0 * k).round() as i64 } }).to_string();
    web::cdp(&wv, "Page.setFontSizes", &json);
    aplicar_texto(&wv, k);
}
/// o tamanho do texto da aba de novo (cada página nova perde a regra)
pub fn aplicar_texto(wv: &ICoreWebView2, k: f64) {
    // o tamanho padrão do motor e a fonte da raiz: os sites em rem/em crescem só no texto (o zoom da página não muda)
    let css = if (k - 1.0).abs() < 0.01 { String::new() } else { format!("html{{font-size:{}% !important}}", (k * 100.0).round()) };
    let js = format!(
        "(()=>{{let s=document.getElementById('__sf_texto');if(!s){{s=document.createElement('style');s.id='__sf_texto';(document.head||document.documentElement).appendChild(s)}}s.textContent={}}})()",
        serde_json::to_string(&css).unwrap_or_default()
    );
    web::script(wv, &js, |_| {});
}

// ------------------------------------------------------------------ colar sem estilo
pub fn colar_estilo() {
    let Some(txt) = clipboard_get_text(a().hwnd) else { return };
    let tb = a().cur();
    let Some(wv) = tb.wv.clone().filter(|_| !tb.inicio) else { return };
    let js = format!("document.execCommand('insertText',false,{})", serde_json::to_string(&txt).unwrap_or_default());
    web::script(&wv, &js, |_| {});
}

// ------------------------------------------------------------------ legendas ao vivo
/// Visualizar > Legendas ao Vivo: liga/desliga as do Windows 11 com o atalho dele (Win+Ctrl+L); sem ele, abre o
/// programa das legendas
pub fn legendas() {
    use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
    let tecla = |vk: VIRTUAL_KEY, solta: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if solta { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: 0 } },
    };
    let seq = [tecla(VK_LWIN, false), tecla(VK_LCONTROL, false), tecla(VIRTUAL_KEY(b'L' as u16), false), tecla(VIRTUAL_KEY(b'L' as u16), true), tecla(VK_LCONTROL, true), tecla(VK_LWIN, true)];
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let existe = std::path::Path::new(&format!("{sys}\\System32\\LiveCaptions.exe")).exists();
    if existe && unsafe { SendInput(&seq, std::mem::size_of::<INPUT>() as i32) } == seq.len() as u32 {
        return;
    }
    legendas_programa();
}
fn legendas_programa() {
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let exe = format!("{sys}\\System32\\LiveCaptions.exe");
    if !std::path::Path::new(&exe).exists() || !shell_open(&exe, None) {
        message_box(&t("Live Captions need Windows 11 (22H2 or later)."), "Safari", MB_OK | MB_ICONINFORMATION);
    }
}

// ------------------------------------------------------------------ economia de memória
/// timer 13, a cada minuto: suspende as abas de fundo paradas há mais de N minutos (sem som, carregadas)
pub fn economizar() {
    let min = a().ajustes.suspender_min;
    if min <= 0 {
        return;
    }
    let agora = crate::tick();
    let atual = a().atual;
    let parceira = a().dividida.map(|d| d.0);
    for (i, tb) in a().abas.iter_mut().enumerate() {
        if i == atual || Some(tb.id) == parceira || tb.som || tb.inicio || tb.suspensa || tb.carregando {
            continue;
        }
        if agora.wrapping_sub(tb.visto) < (min as u32).saturating_mul(60_000) {
            continue;
        }
        let Some(wv) = tb.wv.clone() else { continue };
        tb.suspensa = true;
        if let Ok(w3) = wv.cast::<ICoreWebView2_3>() {
            unsafe {
                let _ = w3.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
            }
        }
    }
    crate::invalidar();
}
/// a aba aparece (posicionar): pede memória normal e esquece a suspensão; as escondidas pedem pouca
pub fn nivel_de_memoria(tb: &mut crate::Aba, visivel: bool) {
    if visivel {
        tb.visto = crate::tick();
        tb.suspensa = false;
    }
    let Some(wv) = tb.wv.clone() else { return };
    if let Ok(w19) = wv.cast::<ICoreWebView2_19>() {
        unsafe {
            let _ = w19.SetMemoryUsageTargetLevel(if visivel || a().ajustes.suspender_min <= 0 { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW });
        }
    }
}

// ------------------------------------------------------------------ mídia
/// pausa vídeo e áudio de todas as abas
pub fn pausar_tudo() {
    for tb in &a().abas {
        if let Some(wv) = tb.wv.clone().filter(|_| tb.som) {
            web::script(&wv, "document.querySelectorAll('video,audio').forEach(m=>m.pause())", |_| {});
        }
    }
}
/// saindo de uma aba com vídeo tocando: Picture in Picture automático (como o do Chrome e do Safari)
pub fn pip_ao_sair(tb: &crate::Aba) {
    if !a().ajustes.pip_auto || !tb.som || tb.inicio {
        return;
    }
    let Some(wv) = tb.wv.clone() else { return };
    let js = "(()=>{const v=[...document.querySelectorAll('video')].filter(v=>!v.paused&&!v.muted&&v.readyState>2).sort((a,b)=>b.clientWidth*b.clientHeight-a.clientWidth*a.clientHeight)[0];if(v&&!document.pictureInPictureElement&&!v.disablePictureInPicture)v.requestPictureInPicture().catch(()=>{})})()";
    let json = serde_json::json!({ "expression": js, "userGesture": true }).to_string();
    web::cdp(&wv, "Runtime.evaluate", &json);
}
/// a aba voltou: sai do Picture in Picture que ela mesma abriu
pub fn pip_ao_voltar(tb: &crate::Aba) {
    if !a().ajustes.pip_auto {
        return;
    }
    if let Some(wv) = tb.wv.clone() {
        web::script(&wv, "document.pictureInPictureElement&&document.exitPictureInPicture().catch(()=>{})", |_| {});
    }
}

// ------------------------------------------------------------------ os painéis (QR, resumo, tarefas)
#[derive(Clone, Debug)]
pub struct Processo {
    pub pid: u32,
    pub tipo: String,
    pub nome: String,
    pub mb: f64,
    pub pode_encerrar: bool,
}
#[derive(Clone, Debug)]
pub enum Sobre {
    /// o endereço e os módulos do código (true = escuro)
    Qr(String, Vec<Vec<bool>>),
    /// o título, as frases e quem resumiu ("" = o resumo feito aqui)
    Resumo(String, Vec<String>, String),
    /// resumindo (o título e o serviço): o painel abre já e fechar cancela
    Resumindo(String, String),
    Tarefas(Vec<Processo>),
}

/// Compartilhar > Código QR: o endereço da página num QR (qrcodegen, correção média)
pub fn qr() {
    let tb = a().cur();
    if tb.inicio || tb.url.is_empty() {
        return;
    }
    let url = tb.url.clone();
    let Ok(q) = qrcodegen::QrCode::encode_text(&url, qrcodegen::QrCodeEcc::Medium) else { return };
    let n = q.size();
    let m: Vec<Vec<bool>> = (0..n).map(|y| (0..n).map(|x| q.get_module(x, y)).collect()).collect();
    crate::abrir_sobre(Sobre::Qr(url, m));
}

/// Visualizar > Resumir a Página: o texto do artigo (o mesmo que o Leitor usa) e as frases que mais pesam, na ordem
pub fn resumir() {
    let tb = a().cur();
    let Some(wv) = tb.wv.clone().filter(|_| !tb.inicio) else { return };
    let titulo = tb.titulo.clone();
    let js = "(()=>{const e=document.querySelector('article,main,[role=main]')||document.body;const c=e.cloneNode(true);c.querySelectorAll('nav,header,footer,aside,script,style,noscript,form,figure,button').forEach(x=>x.remove());return (c.innerText||'').slice(0,60000)})()";
    web::script(&wv, js, move |r| {
        let txt = serde_json::from_str::<String>(&r).unwrap_or_default();
        if txt.trim().chars().count() < 200 {
            message_box(&t("This page doesn't have enough text to summarize."), "Safari", MB_OK | MB_ICONINFORMATION);
            return;
        }
        // a ordem dos serviços (Ajustes > Avançado > Resumo); o primeiro que responder fica, os que falharem viram aviso
        let ordem = ordem_dos_servicos();
        let primeiro = ordem.first().copied().unwrap_or(Servico::Local);
        if primeiro == Servico::Local {
            let frases = resumo(&txt, 5);
            if frases.is_empty() {
                message_box(&t("This page doesn't have enough text to summarize."), "Safari", MB_OK | MB_ICONINFORMATION);
                return;
            }
            crate::abrir_sobre(Sobre::Resumo(titulo, frases, String::new()));
            return;
        }
        // o painel abre já, dizendo quem está resumindo; fechar o painel cancela (o CLI é encerrado)
        let geracao = RESUMO_GERACAO.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        crate::abrir_sobre(Sobre::Resumindo(titulo.clone(), primeiro.nome()));
        let chave = chave_ia();
        let h = a().hwnd.0 as isize;
        std::thread::spawn(move || {
            let mut avisos: Vec<String> = Vec::new();
            for sv in ordem {
                if RESUMO_GERACAO.load(std::sync::atomic::Ordering::SeqCst) != geracao {
                    return;
                }
                let r = match sv {
                    Servico::ClaudeCode => resumo_cli(true, &txt, geracao),
                    Servico::Codex => resumo_cli(false, &txt, geracao),
                    Servico::Api => resumo_ia(&chave, &txt),
                    Servico::Local => {
                        let f = resumo(&txt, 5);
                        if f.is_empty() {
                            Err(t("This page doesn't have enough text to summarize."))
                        } else {
                            Ok(f)
                        }
                    }
                };
                match r {
                    Ok(linhas) => {
                        let mut origem = sv.assinatura();
                        if !avisos.is_empty() {
                            origem = format!("{origem} — {}", avisos.join(" · "));
                        }
                        web::postar_em(HWND(h as *mut _), web::Ev::ResumoIA(geracao, titulo.clone(), Ok((linhas, origem))));
                        return;
                    }
                    Err(e) => avisos.push(format!("{}: {}", sv.nome(), e)),
                }
            }
            web::postar_em(HWND(h as *mut _), web::Ev::ResumoIA(geracao, titulo, Err(avisos.join("\n"))));
        });
    });
}

// ------------------------------------------------------------------ os serviços do resumo
/// quem resume: o Claude Code ou o Codex já instalados no PC (CLI local, a conta do usuário), a API do Claude (a chave
/// do usuário) ou o resumo feito aqui. Automático: o primeiro que existir, nessa ordem
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Servico {
    ClaudeCode,
    Codex,
    Api,
    Local,
}
impl Servico {
    pub fn nome(self) -> String {
        match self {
            Servico::ClaudeCode => "Claude Code".into(),
            Servico::Codex => "Codex".into(),
            Servico::Api => t("Claude API"),
            Servico::Local => t("This computer"),
        }
    }
    /// o rodapé do painel: quem resumiu
    fn assinatura(self) -> String {
        match self {
            Servico::ClaudeCode => t("Summarized by Claude Code."),
            Servico::Codex => t("Summarized by Codex."),
            Servico::Api => t("Summarized by Claude with your API key."),
            Servico::Local => String::new(),
        }
    }
}
/// a escolha dos Ajustes vem primeiro; depois os outros na ordem do Automático, e por último o resumo feito aqui
pub fn ordem_dos_servicos() -> Vec<Servico> {
    let existe = |s: Servico| match s {
        Servico::ClaudeCode => acha_claude().is_some(),
        Servico::Codex => acha_codex().is_some(),
        Servico::Api => !chave_ia().is_empty(),
        Servico::Local => true,
    };
    let auto = [Servico::ClaudeCode, Servico::Codex, Servico::Api, Servico::Local];
    let escolhido = match a().ajustes.resumo_servico.as_str() {
        "claude_code" => Some(Servico::ClaudeCode),
        "codex" => Some(Servico::Codex),
        "api" => Some(Servico::Api),
        "local" => Some(Servico::Local),
        _ => None,
    };
    let mut v: Vec<Servico> = Vec::new();
    if let Some(e) = escolhido {
        v.push(e);
    }
    for s in auto {
        if !v.contains(&s) && existe(s) {
            v.push(s);
        }
    }
    // a escolha explícita fica mesmo sem o programa (o painel diz que ele não foi achado)
    v
}
/// o resumo em andamento (o painel fechado ou outro pedido muda o número: o CLI é encerrado)
pub static RESUMO_GERACAO: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn cancelar_resumo() {
    RESUMO_GERACAO.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// o Claude Code instalado: no PATH, em %USERPROFILE%\.local\bin, em %APPDATA%\npm ou em %LOCALAPPDATA%\Programs
pub fn acha_claude() -> Option<String> {
    let no_path = std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).find_map(|d| ["claude.exe", "claude.cmd"].iter().map(|n| d.join(n)).find(|f| f.is_file())));
    if let Some(f) = no_path {
        return Some(f.to_string_lossy().into_owned());
    }
    let var = |k: &str| std::env::var_os(k).map(std::path::PathBuf::from);
    let mut c: Vec<std::path::PathBuf> = Vec::new();
    if let Some(h) = var("USERPROFILE") {
        c.push(h.join(".local").join("bin").join("claude.exe"));
    }
    if let Some(ad) = var("APPDATA") {
        c.push(ad.join("npm").join("claude.cmd"));
    }
    if let Some(la) = var("LOCALAPPDATA") {
        let progs = la.join("Programs");
        c.push(progs.join("claude").join("claude.exe"));
        c.push(progs.join("Claude Code").join("claude.exe"));
        c.push(progs.join("claude-code").join("claude.exe"));
    }
    c.into_iter().find(|f| f.is_file()).map(|f| f.to_string_lossy().into_owned())
}
/// o Codex instalado: o CLI que vem no app Codex (o mais novo), o do PATH, o do npm e a cópia do .sandbox-bin (a mesma
/// busca da Ilha, siri.rs do Shell)
pub fn acha_codex() -> Option<String> {
    let mut do_app: Vec<std::path::PathBuf> = std::fs::read_dir(r"C:\Program Files\WindowsApps")
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("OpenAI.Codex_"))).collect())
        .unwrap_or_default();
    do_app.sort_by_key(|p| {
        let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        n.trim_start_matches("OpenAI.Codex_").split('_').next().unwrap_or("").split('.').map(|x| x.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>()
    });
    if let Some(p) = do_app.iter().rev().map(|d| d.join("app").join("resources").join("codex.exe")).find(|p| p.is_file()) {
        return Some(p.to_string_lossy().into_owned());
    }
    let no_path = std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).find_map(|d| ["codex.exe", "codex.cmd"].iter().map(|n| d.join(n)).find(|f| f.is_file())));
    if let Some(f) = no_path {
        return Some(f.to_string_lossy().into_owned());
    }
    let home = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from)?;
    [home.join("AppData").join("Roaming").join("npm").join("codex.cmd"), home.join(".codex").join(".sandbox-bin").join("codex.exe")].into_iter().find(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned())
}
/// o motivo que o CLI deu (não logado, limite de uso...): a linha de erro, senão a primeira que não é aviso
fn motivo_da_falha(saida: &str) -> String {
    let linhas: Vec<&str> = saida.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    linhas
        .iter()
        .find(|l| l.starts_with("ERROR") || l.starts_with("Error") || l.contains("Failed to") || l.contains("login") || l.contains("usage limit"))
        .or_else(|| linhas.iter().find(|l| !l.to_lowercase().starts_with("warning") && !l.starts_with("user (")))
        .map(|l| l.trim_start_matches("ERROR:").trim())
        .unwrap_or("")
        .chars()
        .take(200)
        .collect()
}
/// o resumo pelo CLI local, numa pasta temporária, com a página pela entrada padrão, 60 s no máximo. Claude Code no modo
/// mais restrito que ele tem (--restricted, nenhuma ferramenta, sem MCP, sem gravar a sessão); Codex só de leitura, sem
/// aprovação automática de comandos, sem gravar a sessão
fn resumo_cli(claude: bool, txt: &str, geracao: u32) -> std::result::Result<Vec<String>, String> {
    let exe = if claude { acha_claude() } else { acha_codex() }.ok_or_else(|| t("It isn't installed on this computer."))?;
    let q = |e: &str| if e.contains(' ') { format!("\"{e}\"") } else { e.to_string() };
    let comando = if claude {
        format!("{} -p --restricted --tools \"\" --strict-mcp-config --no-session-persistence --permission-mode dontAsk --disable-slash-commands 2>&1", q(&exe))
    } else {
        // o motivo das falhas (sem login, limite de uso) o Codex escreve na saída de erro: vai junto (2>&1)
        format!("{} exec --skip-git-repo-check --sandbox read-only --ephemeral --color never --output-last-message ultima.txt - 2>&1", q(&exe))
    };
    // o cmd /c com o caminho entre aspas precisa das aspas de fora
    let comando = if comando.starts_with('"') { format!("\"{comando}\"") } else { comando };
    let idioma = crate::traducao::nome_do_idioma(&comum::idioma::code().to_ascii_lowercase());
    let texto: String = txt.chars().take(60_000).collect();
    let pedido = format!("Summarize the web page below in {idioma}, in at most 5 short bullet points that capture its main ideas. Do not run commands, read files or use any tool. Reply with only the bullet points, one per line, each starting with \"- \".\n\n<page>\n{texto}\n</page>\n");
    let ultima = std::env::temp_dir().join("WacOS-Siri").join("ultima.txt");
    let _ = std::fs::remove_file(&ultima);
    comum::siri::LIMITE_CLI.store(60, std::sync::atomic::Ordering::Relaxed);
    let cancelado = move || RESUMO_GERACAO.load(std::sync::atomic::Ordering::SeqCst) != geracao;
    let (mut saida, codigo, tempo) = comum::siri::roda_cli(&comando, &pedido, Some(&cancelado));
    if !claude {
        // o Codex grava só a última mensagem num arquivo (a saída padrão traz o andamento)
        if let Ok(b) = std::fs::read(&ultima) {
            saida = String::from_utf8_lossy(&b).into_owned();
        }
        let _ = std::fs::remove_file(&ultima);
    }
    if tempo {
        return Err(t("It took longer than 60 seconds."));
    }
    if cancelado() {
        return Err(t("Canceled."));
    }
    let linhas: Vec<String> = saida.lines().map(|l| l.trim()).filter(|l| l.starts_with("- ") || l.starts_with("• ") || l.starts_with("* ")).map(|l| l[2..].trim().to_string()).filter(|l| !l.is_empty()).take(6).collect();
    if codigo != 0 || linhas.is_empty() {
        let motivo = motivo_da_falha(&saida);
        return Err(if motivo.is_empty() { t("It didn't answer. Open it once and sign in.") } else { motivo });
    }
    Ok(linhas)
}
// ------------------------------------------------------------------ resumo com IA (a chave do usuário)
/// a chave da API do Claude que o usuário colou em Ajustes > Avançado (DPAPI, fora do perfil)
fn arquivo_chave_ia() -> std::path::PathBuf {
    dados::pasta().join("resumo_ia.dat")
}
pub fn chave_ia() -> String {
    std::fs::read(arquivo_chave_ia()).ok().and_then(|b| crate::senhas::dpapi_abrir(&b)).map(|b| String::from_utf8_lossy(&b).trim().to_string()).unwrap_or_default()
}
pub fn guardar_chave_ia(k: &str) {
    let k = k.trim();
    if k.is_empty() {
        let _ = std::fs::remove_file(arquivo_chave_ia());
    } else if let Some(c) = crate::senhas::dpapi_cifrar(k.as_bytes()) {
        let _ = std::fs::write(arquivo_chave_ia(), c);
    }
}
/// o resumo pela API de mensagens do Claude (HTTPS direto: o Rust não tem SDK oficial). Claude Opus 5.5 com esforço
/// baixo (um resumo não precisa de mais) e o fallback do servidor ligado, para uma recusa não deixar o resumo vazio.
/// O texto da página só sai daqui quando o usuário pede o resumo
fn resumo_ia(chave: &str, txt: &str) -> std::result::Result<Vec<String>, String> {
    let idioma = crate::traducao::nome_do_idioma(&comum::idioma::code().to_ascii_lowercase());
    // a página inteira (até 150 mil caracteres, ~40 mil tokens: o modelo aceita bem mais; o limite é o do texto lido)
    let texto: String = txt.chars().take(150_000).collect();
    let pedido = format!("Summarize the web page below in {idioma}, in at most 5 short bullet points that capture its main ideas. Reply with only the bullet points, one per line, each starting with \"- \".\n\n<page>\n{texto}\n</page>");
    let corpo = serde_json::json!({
        "model": "claude-opus-5-5",
        "max_tokens": 16000,
        "output_config": { "effort": "low" },
        "fallbacks": "default",
        "messages": [{ "role": "user", "content": pedido }],
    })
    .to_string();
    let cab = format!("x-api-key: {chave}\r\nanthropic-version: 2026-10-21\r\nanthropic-beta: server-side-fallback-2026-07-01\r\nContent-Type: application/json\r\n");
    let r = crate::traducao::post("api.anthropic.com", "/v1/messages", &cab, corpo.as_bytes()).ok_or_else(|| t("Claude didn't answer. Check the API key in Settings > Advanced and the internet connection."))?;
    let v: serde_json::Value = serde_json::from_slice(&r).map_err(|_| t("Claude didn't answer. Check the API key in Settings > Advanced and the internet connection."))?;
    if v.get("stop_reason").and_then(|s| s.as_str()) == Some("refusal") {
        return Err(t("Claude declined to summarize this page."));
    }
    // o texto de todos os blocos de texto (a resposta é uma lista de blocos)
    let texto: String = v.get("content").and_then(|c| c.as_array()).map(|a_| a_.iter().filter(|b| b.get("type").and_then(|x| x.as_str()) == Some("text")).filter_map(|b| b.get("text").and_then(|x| x.as_str())).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    let linhas: Vec<String> = texto.lines().map(|l| l.trim().trim_start_matches(['-', '•', '*']).trim().to_string()).filter(|l| !l.is_empty()).take(6).collect();
    if linhas.is_empty() {
        Err(t("Claude didn't answer. Check the API key in Settings > Advanced and the internet connection."))
    } else {
        Ok(linhas)
    }
}

/// resumo extrativo: cada frase vale a soma do peso das palavras dela (frequência no texto, sem as muito comuns),
/// dividida pelo tamanho; ficam as `n` melhores, na ordem do texto
pub fn resumo(txt: &str, n: usize) -> Vec<String> {
    let mut frases: Vec<String> = Vec::new();
    for par in txt.split('\n') {
        let mut cur = String::new();
        for c in par.chars() {
            cur.push(c);
            if matches!(c, '.' | '!' | '?' | '。' | '！' | '？') {
                let f = cur.trim().to_string();
                if f.chars().count() > 40 {
                    frases.push(f);
                }
                cur.clear();
            }
        }
        let f = cur.trim().to_string();
        if f.chars().count() > 60 {
            frases.push(f);
        }
    }
    if frases.len() < 3 {
        return Vec::new();
    }
    let palavras = |f: &str| f.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 3).map(|w| w.to_lowercase()).collect::<Vec<_>>();
    let mut freq: std::collections::HashMap<String, f32> = std::collections::HashMap::new();
    for f in &frases {
        for w in palavras(f) {
            *freq.entry(w).or_default() += 1.0;
        }
    }
    // as palavras que aparecem em quase todas as frases são de ligação (que, para, with, the...): pesam pouco
    let total = frases.len() as f32;
    let mut nota: Vec<(usize, f32)> = frases
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let ws = palavras(f);
            let s: f32 = ws.iter().map(|w| {
                let k = freq.get(w).copied().unwrap_or(0.0);
                if k > total * 0.5 {
                    0.0
                } else {
                    k
                }
            }).sum();
            // um pouco mais para o começo do texto (a introdução costuma dizer o assunto)
            let posicao = 1.0 + 0.3 * (1.0 - i as f32 / total);
            (i, s / (ws.len() as f32).sqrt().max(1.0) * posicao)
        })
        .collect();
    nota.sort_by(|a_, b| b.1.partial_cmp(&a_.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut escolhidas: Vec<usize> = nota.iter().take(n).map(|x| x.0).collect();
    escolhidas.sort();
    escolhidas.into_iter().map(|i| frases[i].clone()).collect()
}

/// Janela > Gerenciador de Tarefas do navegador: os processos do motor, com a memória e as páginas de cada um
pub fn tarefas() {
    let Some(env) = a().env.clone() else { return };
    let Ok(e13) = env.cast::<ICoreWebView2Environment13>() else { return };
    let h = GetProcessExtendedInfosCompletedHandler::create(Box::new(|_, lista| {
        let mut v: Vec<Processo> = Vec::new();
        if let Some(lista) = lista {
            unsafe {
                let mut n = 0u32;
                let _ = lista.Count(&mut n);
                for i in 0..n {
                    let Ok(x) = lista.GetValueAtIndex(i) else { continue };
                    let Ok(info) = x.ProcessInfo() else { continue };
                    let mut pid = 0i32;
                    let _ = info.ProcessId(&mut pid);
                    let mut k = COREWEBVIEW2_PROCESS_KIND::default();
                    let _ = info.Kind(&mut k);
                    // as páginas desse processo (o endereço de cada quadro)
                    let mut paginas: Vec<String> = Vec::new();
                    if let Ok(it) = x.AssociatedFrameInfos().and_then(|c| c.GetIterator()) {
                        let mut tem = BOOL(0);
                        while it.HasCurrent(&mut tem).is_ok() && tem.as_bool() {
                            if let Ok(f) = it.GetCurrent() {
                                let mut p = comum::windows::core::PWSTR::null();
                                if f.Source(&mut p).is_ok() && !p.is_null() {
                                    let s = p.to_string().unwrap_or_default();
                                    let d = dados::dominio(&s);
                                    if !d.is_empty() && !paginas.contains(&d) {
                                        paginas.push(d);
                                    }
                                }
                            }
                            let mut prox = BOOL(0);
                            if it.MoveNext(&mut prox).is_err() || !prox.as_bool() {
                                break;
                            }
                        }
                    }
                    let (tipo, pode) = match k {
                        COREWEBVIEW2_PROCESS_KIND_BROWSER => (t("Browser"), false),
                        COREWEBVIEW2_PROCESS_KIND_RENDERER => (t("Tab"), true),
                        COREWEBVIEW2_PROCESS_KIND_GPU => (t("GPU Process"), false),
                        _ => (t("Utility"), true),
                    };
                    // o nome: o título da aba cujo site está nesse processo
                    let nome = paginas
                        .iter()
                        .find_map(|d| a().abas.iter().find(|tb| dados::dominio(&tb.url) == *d).map(|tb| if tb.titulo.is_empty() { d.clone() } else { tb.titulo.clone() }))
                        .or_else(|| paginas.first().cloned())
                        .unwrap_or_default();
                    v.push(Processo { pid: pid as u32, tipo, nome, mb: memoria_mb(pid as u32), pode_encerrar: pode });
                }
            }
        }
        v.sort_by(|a_, b| b.mb.partial_cmp(&a_.mb).unwrap_or(std::cmp::Ordering::Equal));
        crate::abrir_sobre(Sobre::Tarefas(v));
        Ok(())
    }));
    unsafe {
        let _ = e13.GetProcessExtendedInfos(&h);
    }
}
/// a memória própria do processo (MB)
fn memoria_mb(pid: u32) -> f64 {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, false, pid) else { return 0.0 };
        let mut c = PROCESS_MEMORY_COUNTERS_EX { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
        let ok = GetProcessMemoryInfo(h, &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb).is_ok();
        let _ = CloseHandle(h);
        if ok {
            c.PrivateUsage as f64 / (1024.0 * 1024.0)
        } else {
            0.0
        }
    }
}
/// Encerrar Processo: a aba mostra que a página parou (como no Chrome); o motor recria ao recarregar
pub fn encerrar(pid: u32) {
    if message_box(&t("End this process? The pages in it stop until you reload them."), "Safari", MB_OKCANCEL | MB_ICONQUESTION) != IDOK {
        return;
    }
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let _ = TerminateProcess(h, 1);
            let _ = CloseHandle(h);
        }
    }
    crate::fechar_sobre();
    tarefas();
}

#[cfg(test)]
mod testes {
    #[test]
    fn motivo_do_cli() {
        let codex = "warning: Codex is ignoring 1 unrecognized configuration setting.\n  user (C:\\x\\config.toml): `a.b` is ignored.\nERROR: You've hit your usage limit. Try again later.\n";
        assert_eq!(super::motivo_da_falha(codex), "You've hit your usage limit. Try again later.");
        let claude = "Failed to authenticate: this login reached its time limit. Run `claude auth login`\n";
        assert!(super::motivo_da_falha(claude).starts_with("Failed to authenticate"));
        assert_eq!(super::motivo_da_falha(""), "");
    }
    #[test]
    fn resumo() {
        let t = "Rust é uma linguagem de programação focada em segurança de memória e desempenho. A linguagem Rust foi criada pela Mozilla e hoje é mantida por uma fundação independente. Muitos projetos usam Rust para escrever programas rápidos e seguros. O tempo estava bom naquele dia de primavera ensolarado. A segurança de memória do Rust vem do sistema de posse e empréstimo verificado pelo compilador.";
        let r = super::resumo(t, 2);
        assert_eq!(r.len(), 2);
        assert!(!r.iter().any(|f| f.contains("primavera")));
    }
}
