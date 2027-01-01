//! O motor: WebView2 (Chromium do Edge instalado no Windows). Um ambiente por janela e um controlador por aba
//! (cada aba é uma janela-filha do WebView2 dentro da nossa). Os eventos chegam na thread da interface; o que
//! precisa abrir janela ou menu é adiado com PostMessage (não dá para fazer laço modal dentro do evento).

use comum::windows::core::{Interface, PCWSTR, PWSTR};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::windows::Win32::System::WinRT::EventRegistrationToken;
use comum::*;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;

use crate::{a, dados, WM_CMD, WM_WEB};

/// o que muda numa aba (vai para a interface em WM_WEB)
pub enum Ev {
    Pronto,
    Navegando(u32, String),
    Fonte(u32, String),
    Titulo(u32, String),
    Historico(u32, bool, bool),
    Concluido(u32, bool),
    Icone(u32, Vec<u8>),
    Cor(u32, String),
    /// um link pediu janela nova: (endereço, a aba de onde veio)
    NovaJanela(String, u32),
    /// a página da aba ganhou o foco (Tela dividida: a outra metade vira a atual)
    Foco(u32),
    Busca(i32, i32),
    Captura(u32, Vec<u8>),
    Download,
    Fechar(u32),
    /// a página toca som / está muda
    Som(u32, bool, bool),
    /// um vídeo (ou outro elemento) entrou/saiu da tela cheia
    TelaCheia(u32, bool),
    /// PDF exportado (caminho, deu certo)
    Pdf(String, bool),
    /// extensão baixada da loja (id da loja, pasta, deu certo)
    ExtBaixada(String, String, bool),
    /// botão direito na página: o menu do motor vira o nosso (vidro do WacOS)
    Menu(Box<PedidoMenu>),
    /// Ajustes > Geral > "Perguntar onde salvar": o diálogo abre depois, fora do evento
    PerguntarDownload(Box<PedidoDownload>),
    /// um site pediu câmera, microfone, localização...
    Permissao(Box<PedidoPermissao>),
    /// janela pop-up que a página abriu sozinha (bloqueada)
    PopupBloqueado(String),
    /// versão nova de uma extensão baixada (id no motor, pasta, pasta nova)
    ExtAtualizada(String, String, String),
    /// a sincronização com o Chrome terminou (favoritos, visitas, extensões novos)
    Sincronizado(Box<crate::chrome::Lido>),
    /// PDF: uma página desenhada (geração, índice, largura e altura em pontos, a imagem, só o total) e o erro
    PdfPagina(u32, usize, f32, f32, Vec<u8>, bool),
    PdfErro(u32, String),
    /// o resumo da página feito pelo Claude: (título, as linhas ou o erro)
    /// o resumo: (pedido, título, as linhas e quem resumiu, ou os motivos de cada serviço que falhou)
    ResumoIA(u32, String, std::result::Result<(Vec<String>, String), String>),
    /// Sincronizar entre computadores: o que os outros PCs têm (e se avisa o resultado)
    SincronizadoPasta(Box<crate::sincronia::Lidos>, bool),
    /// tradução: (aba, primeiro texto, textos traduzidos, último lote) e o erro do serviço
    Traduzido(u32, usize, Vec<String>, bool),
    ErroTraducao(u32),
    /// a página enviou um formulário com senha: (site, usuário, senha)
    SalvarSenha(String, String, String),
    /// a resposta do Windows Hello (None: sem Hello) e onde fica o botão (para o campo da senha da conta)
    Desbloqueio(Option<bool>, f32, f32, f32, f32),
}

/// um item do menu do motor (lido no evento; o menu abre depois, fora dele)
pub struct ItemMotor {
    pub nome: String,
    pub rotulo: String,
    pub cmd: i32,
    /// 0 comando, 1 caixa, 2 rádio, 3 separador, 4 submenu
    pub tipo: u8,
    pub ativo: bool,
    pub marcado: bool,
    pub atalho: String,
    pub icone: Option<Vec<u8>>,
    pub filhos: Vec<ItemMotor>,
}
pub struct PedidoPermissao {
    pub args: ICoreWebView2PermissionRequestedEventArgs,
    pub adiar: ICoreWebView2Deferral,
    pub dominio: String,
    pub tipo: String,
}
/// o nome guardado de cada tipo de permissão
pub fn tipo_permissao(k: COREWEBVIEW2_PERMISSION_KIND) -> &'static str {
    match k {
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => "microphone",
        COREWEBVIEW2_PERMISSION_KIND_CAMERA => "camera",
        COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => "location",
        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => "notifications",
        COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => "clipboard",
        COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS => "downloads",
        COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS => "sensors",
        _ => "other",
    }
}
pub struct PedidoDownload {
    pub args: ICoreWebView2DownloadStartingEventArgs,
    pub adiar: ICoreWebView2Deferral,
    pub sugerido: String,
}
pub struct PedidoMenu {
    pub args: ICoreWebView2ContextMenuRequestedEventArgs,
    pub adiar: ICoreWebView2Deferral,
    pub itens: Vec<ItemMotor>,
    /// onde abrir (tela)
    pub x: i32,
    pub y: i32,
}

fn ler_itens(c: &ICoreWebView2ContextMenuItemCollection, nivel: u32) -> Vec<ItemMotor> {
    let mut v = Vec::new();
    let mut n = 0u32;
    unsafe {
        let _ = c.Count(&mut n);
        for i in 0..n {
            let Ok(it) = c.GetValueAtIndex(i) else { continue };
            let mut k = COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND::default();
            let _ = it.Kind(&mut k);
            let tipo = match k {
                COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_CHECK_BOX => 1,
                COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_RADIO => 2,
                COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR => 3,
                COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU => 4,
                _ => 0,
            };
            let (mut at, mut mc, mut cmd) = (BOOL(1), BOOL(0), 0i32);
            let _ = it.IsEnabled(&mut at);
            let _ = it.IsChecked(&mut mc);
            let _ = it.CommandId(&mut cmd);
            let icone = it.Icon().ok().and_then(|st| ler_stream(&st));
            let filhos = if tipo == 4 && nivel < 2 { it.Children().map(|c| ler_itens(&c, nivel + 1)).unwrap_or_default() } else { Vec::new() };
            v.push(ItemMotor {
                nome: texto_de(|p| it.Name(p)),
                rotulo: texto_de(|p| it.Label(p)).replace("&&", "\u{1}").replace('&', "").replace('\u{1}', "&"),
                cmd,
                tipo,
                ativo: at.as_bool(),
                marcado: mc.as_bool(),
                atalho: texto_de(|p| it.ShortcutKeyDescription(p)),
                icone,
                filhos,
            });
        }
    }
    v
}

const BORDA_JS: &str = r#"(() => {
  if (window.top !== window) return;
  const montar = () => {
    if (document.getElementById('__wacos_borda')) return;
    const d = document.createElement('div');
    d.id = '__wacos_borda';
    d.setAttribute('aria-hidden', 'true');
    d.style.cssText = 'position:fixed;left:0;right:0;top:0;height:22px;pointer-events:none;z-index:2147483647;' +
      'backdrop-filter:blur(7px) saturate(1.4);-webkit-backdrop-filter:blur(7px) saturate(1.4);' +
      'mask-image:linear-gradient(to bottom,#000 0%,rgba(0,0,0,.55) 45%,transparent 100%);' +
      '-webkit-mask-image:linear-gradient(to bottom,#000 0%,rgba(0,0,0,.55) 45%,transparent 100%);' +
      'opacity:0;transition:opacity .18s ease-out;contain:strict;';
    (document.body || document.documentElement).appendChild(d);
    const ver = () => { d.style.opacity = Math.min(1, (window.scrollY || 0) / 24); };
    addEventListener('scroll', ver, { passive: true });
    ver();
  };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', montar); else montar();
})();"#;

// ------------------------------------------------------------------ o perfil do motor
/// o nível de prevenção de rastreio (Ajustes > Privacidade) e, uma vez por janela, a limpeza dos dados dos sites que
/// ficou marcada ao fechar ("Apagar cookies e dados dos sites ao fechar")
pub fn aplicar_perfil(wv: &ICoreWebView2) {
    static LIMPOU: Global<bool> = Global::new(false);
    unsafe {
        let Ok(p) = wv.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()) else { return };
        if let Ok(p3) = p.cast::<ICoreWebView2Profile3>() {
            let nivel = match a().ajustes.rastreio.as_str() {
                "basico" => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BASIC,
                "estrito" => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT,
                "nenhum" => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_NONE,
                _ => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED,
            };
            let _ = p3.SetPreferredTrackingPreventionLevel(nivel);
        }
        if !std::mem::replace(LIMPOU.get(), true) && !a().privado && dados::limpeza_pendente() {
            if let Ok(p2) = p.cast::<ICoreWebView2Profile2>() {
                let kinds = COREWEBVIEW2_BROWSING_DATA_KINDS(COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE.0 | COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES.0);
                let _ = p2.ClearBrowsingData(kinds, &ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(()))));
            }
            dados::marcar_limpeza(false);
        }
    }
}

// ------------------------------------------------------------------ a página de erro do Safari
/// a última navegação começada em cada aba (as que falham depois de trocadas por outra não viram erro)
static ULTIMA_NAV: Global<Option<std::collections::HashMap<u32, u64>>> = Global::new(None);
fn ultima_navegacao() -> &'static mut std::collections::HashMap<u32, u64> {
    ULTIMA_NAV.get().get_or_insert_with(std::collections::HashMap::new)
}
/// as abas mostrando a página de erro: aba -> o endereço que falhou
static COM_ERRO: Global<Option<std::collections::HashMap<u32, String>>> = Global::new(None);
fn paginas_com_erro() -> &'static mut std::collections::HashMap<u32, String> {
    COM_ERRO.get().get_or_insert_with(std::collections::HashMap::new)
}
/// o motivo da falha nas palavras do Safari do Mac
fn motivo_do_erro(st: COREWEBVIEW2_WEB_ERROR_STATUS, http: i32, host: &str) -> String {
    use crate::texto::t;
    let s = st.0;
    if s == COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED.0 {
        t("Safari can't open the page because your computer isn't connected to the internet.")
    } else if s == COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED.0 {
        format!("{} “{host}”.", t("Safari can't open the page because it can't find the server"))
    } else if s == COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT.0 {
        t("Safari can't open the page because the server took too long to respond.")
    } else if (1..=5).contains(&s) {
        format!("{} “{host}”.", t("Safari can't open the page because it can't establish a secure connection to the server"))
    } else if s == COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE.0 || s == COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT.0 || s == COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET.0 {
        format!("{} “{host}”.", t("Safari can't open the page because it can't connect to the server"))
    } else if http >= 400 {
        format!("{} (HTTP {http})", t("The server refused the request."))
    } else {
        t("Safari can't open the page. Check the address and try again.")
    }
}
/// a página "O Safari não pode abrir a página" no lugar da página de erro do motor
fn pagina_de_erro(id: u32, w: &ICoreWebView2, url: &str, st: COREWEBVIEW2_WEB_ERROR_STATUS, http: i32) {
    use crate::texto::t;
    let host = url.split("://").nth(1).unwrap_or(url).split(['/', ':', '?', '#']).next().unwrap_or("").to_string();
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let html = format!(
        r#"<!doctype html><meta charset=utf-8><title>{aba}</title><style>html,body{{height:100%;margin:0}}body{{font:13px system-ui,-apple-system,'Segoe UI';display:grid;place-items:center;background:#ececec;color:#6e6e73}}main{{max-width:440px;padding:24px;text-align:center}}svg{{width:64px;height:64px;opacity:.55}}h1{{font-size:22px;font-weight:600;color:#3a3a3c;margin:14px 0 10px}}p{{line-height:1.45;margin:0 0 18px}}button{{font:inherit;border:0;border-radius:7px;padding:5px 16px;background:#fff;color:#1d1d1f;box-shadow:0 .5px 2px rgba(0,0,0,.25);cursor:default}}@media(prefers-color-scheme:dark){{body{{background:#1e1e1e;color:#98989d}}h1{{color:#e5e5ea}}button{{background:#3a3a3c;color:#e5e5ea}}}}</style>
<main><svg viewBox="0 0 64 64" fill="none" stroke="currentColor" stroke-width="3"><circle cx="32" cy="32" r="27"/><path d="M32 5v6M32 53v6M5 32h6M53 32h6"/><path d="M24 40l5-11 11-5-5 11z" fill="currentColor" stroke="none"/></svg><h1>{titulo}</h1><p>{motivo}</p><button onclick='chrome.webview.postMessage(JSON.stringify({{sf:"tentar"}}))'>{tentar}</button></main>"#,
        aba = esc(&t("Failed to open page")),
        titulo = esc(&t("Safari Can't Open the Page")),
        motivo = esc(&motivo_do_erro(st, http, &host)),
        tentar = esc(&t("Try Again")),
    );
    paginas_com_erro().insert(id, url.to_string());
    let x = wz(&html);
    unsafe {
        let _ = w.NavigateToString(pc(&x));
    }
}

pub fn postar(e: Ev) {
    postar_em(a().hwnd, e);
}
/// para threads: a janela vem guardada de antes (a thread não lê o estado da janela)
pub fn postar_em(h: HWND, e: Ev) {
    let b = Box::into_raw(Box::new(e));
    unsafe {
        if PostMessageW(h, WM_WEB, WPARAM(0), LPARAM(b as isize)).is_err() {
            drop(Box::from_raw(b));
        }
    }
}

fn pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { p.to_string().unwrap_or_default() };
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    s
}
fn texto_de(f: impl FnOnce(*mut PWSTR) -> comum::windows::core::Result<()>) -> String {
    let mut p = PWSTR::null();
    if f(&mut p).is_ok() {
        pwstr(p)
    } else {
        String::new()
    }
}

/// pasta de dados do Chromium: %LOCALAPPDATA%\WacOS\Safari (cache, cookies, senhas do site)
fn pasta_dados() -> String {
    let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(dados::pasta);
    let p = base.join("WacOS").join("Safari");
    let _ = std::fs::create_dir_all(&p);
    p.to_string_lossy().into_owned()
}

/// O runtime do WebView2 está instalado?
pub fn tem_runtime() -> bool {
    let mut v = PWSTR::null();
    let ok = unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut v) }.is_ok() && !v.is_null();
    let s = pwstr(v);
    ok && !s.is_empty()
}

pub fn iniciar() {
    // um motor que ficou de um Safari fechado à força (a instalação, o Gerenciador de Tarefas) segura a pasta
    // com os argumentos antigos e o motor novo não cria nenhuma aba ("recurso em uso"): encerra antes
    encerrar_motor_orfao();
    iniciar_motor();
}

/// a linha de comando de outro processo (NtQueryInformationProcess, ProcessCommandLineInformation = 60)
fn linha_de_comando(pid: u32) -> Option<String> {
    use comum::windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use comum::windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    type Nqip = unsafe extern "system" fn(HANDLE, u32, *mut core::ffi::c_void, u32, *mut u32) -> i32;
    unsafe {
        let nt = GetModuleHandleW(comum::windows::core::w!("ntdll.dll")).ok()?;
        let f = GetProcAddress(nt, comum::windows::core::s!("NtQueryInformationProcess"))?;
        let f: Nqip = std::mem::transmute(f);
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u8; 32768];
        let mut n = 0u32;
        let st = f(p, 60, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut n);
        let _ = CloseHandle(p);
        if st < 0 {
            return None;
        }
        // UNICODE_STRING { u16 Length; u16 MaximumLength; (padding) PWSTR Buffer } e o texto logo depois
        let len = u16::from_le_bytes([buf[0], buf[1]]) as usize / 2;
        let ptr = usize::from_le_bytes(buf[8..16].try_into().ok()?) as *const u16;
        if ptr.is_null() || len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len)))
    }
}

/// os motores (msedgewebview2 principal) da pasta do Safari: (pid, o dono é um Safari vivo, linha de comando)
fn motores_da_pasta() -> Vec<(u32, bool, String)> {
    use comum::windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    let pasta = format!("{}\\EBWebView", pasta_dados()).to_lowercase();
    let mut procs: Vec<(u32, u32, String)> = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Vec::new() };
        let mut pe = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut pe).is_ok();
        while ok {
            let n = pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(pe.szExeFile.len());
            procs.push((pe.th32ProcessID, pe.th32ParentProcessID, String::from_utf16_lossy(&pe.szExeFile[..n]).to_lowercase()));
            ok = Process32NextW(snap, &mut pe).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    let mut r = Vec::new();
    for (pid, pai, nome) in &procs {
        if nome != "msedgewebview2.exe" {
            continue;
        }
        let Some(cmd) = linha_de_comando(*pid) else { continue };
        let c = cmd.to_lowercase();
        if c.contains("--type=") || !c.contains(&pasta) {
            continue;
        }
        let dono_vivo = procs.iter().any(|(p, _, n)| p == pai && n == "wacossafari.exe");
        r.push((*pid, dono_vivo, cmd));
    }
    r
}

/// encerra o motor da pasta do Safari cujo dono já não é um Safari vivo (só o principal: os filhos saem junto).
/// Devolve quantos encerrou
fn encerrar_motor_orfao() -> usize {
    use comum::windows::Win32::System::Threading::{OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE};
    let mut encerrados = 0;
    for (pid, dono_vivo, cmd) in motores_da_pasta() {
        if dono_vivo {
            continue;
        }
        crate::log(&format!("motor: encerrando o motor órfão {pid} (o Safari dono já fechou): {}", cmd.chars().take(400).collect::<String>()));
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                if TerminateProcess(h, 1).is_ok() {
                    encerrados += 1;
                    let _ = WaitForSingleObject(h, 3000);
                }
                let _ = CloseHandle(h);
            }
        }
    }
    if encerrados > 0 {
        // a pasta só fica livre depois que os filhos também saem
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    encerrados
}

/// `--listar-motores`: só escreve no safari.log os motores da pasta e quais seriam encerrados (diagnóstico)
pub fn listar_motores() {
    let m = motores_da_pasta();
    crate::log(&format!("motores da pasta: {}", m.len()));
    for (pid, dono_vivo, cmd) in m {
        crate::log(&format!("  {pid} {}: {}", if dono_vivo { "dono vivo, fica" } else { "ÓRFÃO, seria encerrado" }, cmd.chars().take(400).collect::<String>()));
    }
}
/// cria o ambiente do motor. Todas as janelas usam a mesma pasta e o motor recusa abas de quem pede argumentos
/// diferentes dos da janela que já está aberta: por isso os argumentos são sempre os mesmos (não dependem de ajustes)
fn iniciar_motor() {
    let opts = CoreWebView2EnvironmentOptions::default();
    unsafe {
        opts.set_language(comum::idioma::locale().to_string());
        opts.set_enable_tracking_prevention(true);
        // extensões do Chrome (Manifest V3): instaladas por perfil (extensoes.rs)
        opts.set_are_browser_extensions_enabled(true);
        // barras de rolagem finas que somem, como as do macOS
        opts.set_scroll_bar_style(COREWEBVIEW2_SCROLLBAR_STYLE_FLUENT_OVERLAY);
        // Ajustes > Segurança: o aviso de site fraudulento é o SmartScreen do motor
        let mut args_ = if a().ajustes.aviso_fraude { "--disable-features=msEdgeShoppingUI" } else { "--disable-features=msSmartScreenProtection,msEdgeShoppingUI" }.to_string();
        // as páginas rolam suaves e esticam nas pontas (o elástico do Chromium, como no Mac). Sempre, e não só com as
        // Animações líquidas: todas as janelas dividem o motor e ele recusa abas de quem pede argumentos diferentes
        args_.push_str(" --enable-features=ElasticOverscroll --enable-smooth-scrolling");
        crate::log(&format!("motor: criando o ambiente (pasta {}, argumentos: {args_})", pasta_dados()));
        opts.set_additional_browser_arguments(args_);
    }
    let opts: ICoreWebView2EnvironmentOptions = opts.into();
    let dir = wz(&pasta_dados());
    let h = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
        if hr.is_err() || env.is_none() {
            crate::log(&format!("motor: o ambiente NÃO foi criado ({hr:?})"));
        } else {
            let mut v = PWSTR::null();
            let ver = env.as_ref().and_then(|e| unsafe { e.BrowserVersionString(&mut v) }.ok().map(|_| pwstr(v))).unwrap_or_default();
            crate::log(&format!("motor: ambiente criado (WebView2 {ver})"));
        }
        if hr.is_err() || env.is_none() {
            a().erro_motor = true;
            crate::invalidar();
            return Ok(());
        }
        crate::medir("ambiente do motor criado");
        a().env = env;
        let ids: Vec<u32> = a().abas.iter().filter(|t| t.ctl.is_none()).map(|t| t.id).collect();
        for id in ids {
            criar(id);
        }
        Ok(())
    }));
    unsafe {
        if CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), pc(&dir), &opts, &h).is_err() {
            a().erro_motor = true;
        }
    }
}

thread_local! {
    /// pedidos de janela nova esperando a aba que vai recebê-los: (aba de origem, pedido, adiamento)
    static JANELAS_PEDIDAS: std::cell::RefCell<Vec<(u32, ICoreWebView2NewWindowRequestedEventArgs, ICoreWebView2Deferral)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// já com a aba nova escolhida: id da aba nova -> (pedido, adiamento)
    static JANELAS_DA_ABA: std::cell::RefCell<Vec<(u32, ICoreWebView2NewWindowRequestedEventArgs, ICoreWebView2Deferral)>> = const { std::cell::RefCell::new(Vec::new()) };
}
fn pedido_de(origem: u32) -> Option<(ICoreWebView2NewWindowRequestedEventArgs, ICoreWebView2Deferral)> {
    JANELAS_PEDIDAS.with(|m| {
        let mut m = m.borrow_mut();
        let i = m.iter().position(|(o, _, _)| *o == origem)?;
        let (_, a_, d) = m.remove(i);
        Some((a_, d))
    })
}
/// o pedido de janela nova da aba `origem` vai para a aba nova `nova` (o motor dela é entregue ao criar)
pub fn janela_para_aba(origem: u32, nova: u32) {
    if let Some((a_, d)) = pedido_de(origem) {
        JANELAS_DA_ABA.with(|m| m.borrow_mut().push((nova, a_, d)));
    }
}
/// o pedido de janela nova da aba `origem` não vira aba ligada (container, web app, aba fechando): só libera
pub fn soltar_janela(origem: u32) {
    if let Some((_, d)) = pedido_de(origem) {
        unsafe {
            let _ = d.Complete();
        }
    }
}
/// a aba nova não chegou a ter motor (fechou antes): libera o pedido
pub fn soltar_janela_da_aba(id: u32) {
    let p = JANELAS_DA_ABA.with(|m| {
        let mut m = m.borrow_mut();
        let i = m.iter().position(|(n, _, _)| *n == id)?;
        Some(m.remove(i))
    });
    if let Some((_, _, d)) = p {
        unsafe {
            let _ = d.Complete();
        }
    }
}

/// cria o controlador da aba (assíncrono). Janela privada: InPrivate; perfil: um ProfileName próprio.
pub fn criar(id: u32) {
    let Some(env) = a().env.clone() else { return };
    if let Some(t) = a().aba_mut(id) {
        if t.criando || t.ctl.is_some() {
            return;
        }
        t.criando = true;
    }
    let h = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |hr, ctl| {
        if let Err(e) = &hr {
            crate::log(&format!("aba {id}: o controlador NÃO foi criado ({e:?})"));
            // ERROR_BUSY / ERROR_INVALID_STATE: a pasta do motor está com outro processo do motor
            let c = e.code().0 as u32;
            if c == 0x800700AA || c == 0x8007139F {
                crate::log("motor: a pasta está com outro motor de argumentos diferentes; feche todas as janelas do Safari e abra de novo");
                a().erro_motor = true;
                crate::invalidar();
            }
        }
        if let (true, Some(ctl)) = (hr.is_ok(), ctl) {
            configurar(id, ctl);
        } else if let Some(t) = a().aba_mut(id) {
            t.criando = false;
        }
        Ok(())
    }));
    unsafe {
        let hwnd = a().hwnd;
        if let Ok(env10) = env.cast::<ICoreWebView2Environment10>() {
            if let Ok(o) = env10.CreateCoreWebView2ControllerOptions() {
                let _ = o.SetIsInPrivateModeEnabled(BOOL::from(a().privado));
                // Containers: a aba num container tem um perfil próprio do motor (cookies e logins separados)
                let container = a().aba(id).map(|t| t.container.clone()).unwrap_or_default();
                let nome_perfil = if container.is_empty() { a().perfil_motor() } else { format!("{}-c-{}", a().perfil_motor(), container) };
                let perfil = wz(&nome_perfil);
                let _ = o.SetProfileName(pc(&perfil));
                if env10.CreateCoreWebView2ControllerWithOptions(hwnd, &o, &h).is_ok() {
                    return;
                }
            }
        }
        let _ = env.CreateCoreWebView2Controller(hwnd, &h);
    }
}

fn configurar(id: u32, ctl: ICoreWebView2Controller) {
    // a aba fechou (ou o Grupo de Abas trocou) enquanto o motor criava: fecha o controlador, senão a página ficava
    // viva e escondida (carregando, tocando som)
    if a().aba(id).is_none() {
        soltar_janela_da_aba(id);
        fechar(&ctl);
        return;
    }
    let Ok(wv) = (unsafe { ctl.CoreWebView2() }) else {
        // sem o CoreWebView2 a aba tenta de novo na próxima vez (criando = true travava a aba sem motor)
        if let Some(t) = a().aba_mut(id) {
            t.criando = false;
        }
        fechar(&ctl);
        return;
    };
    unsafe {
        // Tahoe / Golden Gate: o efeito da borda de rolagem do Safari 26. O conteúdo que passa pela borda de cima da
        // página fica desfocado (backdrop-filter do próprio Chromium) e some na cor da barra, só depois de rolar.
        // A faixa não recebe cliques (pointer-events: none) e não entra nos quadros (iframes).
        if crate::ui::borda_de_rolagem() {
            let js = wz(BORDA_JS);
            let _ = wv.AddScriptToExecuteOnDocumentCreated(pc(&js), &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(()))));
        }
        // Senhas: o formulário enviado avisa o Safari (o cofre pergunta se guarda)
        if !a().privado {
            let js = wz(crate::senhas::CAPTURA_JS);
            let _ = wv.AddScriptToExecuteOnDocumentCreated(pc(&js), &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(()))));
        }
        // as mensagens dos scripts do Safari na página (chrome.webview.postMessage com {"sf": ...})
        let mut tk0 = EventRegistrationToken::default();
        let _ = wv.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let origem = texto_de(|p| args.Source(p));
                let txt = texto_de(|p| args.TryGetWebMessageAsString(p));
                if txt.len() > 64 * 1024 {
                    return Ok(());
                }
                if let Ok(j) = serde_json::from_str::<serde_json::Value>(&txt) {
                    match j.get("sf").and_then(|v| v.as_str()) {
                        Some("senha") => crate::senhas::mensagem(&origem, &j),
                        // "Tentar de Novo" da página de erro do Safari (só da própria página dele)
                        Some("tentar") if origem.starts_with("data:") || origem.starts_with("about:") || origem.is_empty() => {
                            if let Some(u) = paginas_com_erro().remove(&id) {
                                if let Some(w) = a().aba(id).and_then(|t| t.wv.clone()) {
                                    navegar_wv(&w, &u);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Ok(())
            })),
            &mut tk0,
        );
        if let Ok(st) = wv.Settings() {
            let _ = st.SetIsStatusBarEnabled(true);
            let _ = st.SetAreDevToolsEnabled(true);
            let _ = st.SetIsZoomControlEnabled(true);
            if let Ok(s4) = st.cast::<ICoreWebView2Settings4>() {
                // AutoPreenchimento: senhas e formulários (guardados no perfil do Chromium; Ajustes > Preenchimento)
                // as senhas ficam com o cofre do Safari (senhas.rs): o balão do motor competiria com a pergunta dele
                let _ = s4.SetIsPasswordAutosaveEnabled(false);
                let _ = s4.SetIsGeneralAutofillEnabled(a().ajustes.autofill_geral);
            }
            let _ = st.SetIsScriptEnabled(a().ajustes.javascript);
            if let Ok(s8) = st.cast::<ICoreWebView2Settings8>() {
                let _ = s8.SetIsReputationCheckingRequired(a().ajustes.aviso_fraude);
            }
            if let Ok(s3) = st.cast::<ICoreWebView2Settings3>() {
                // os atalhos do navegador ficam com a gente (AcceleratorKeyPressed), menos os da página
                let _ = s3.SetAreBrowserAcceleratorKeysEnabled(true);
            }
        }
        if let Ok(c2) = ctl.cast::<ICoreWebView2Controller2>() {
            let bg = crate::ui::fundo_pagina();
            let _ = c2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 255, R: (bg.r * 255.0) as u8, G: (bg.g * 255.0) as u8, B: (bg.b * 255.0) as u8 });
        }
        if let Ok(w13) = wv.cast::<ICoreWebView2_13>() {
            if let Ok(p) = w13.Profile() {
                let _ = p.SetPreferredColorScheme(if crate::escuro() { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK } else { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT });
            }
        }
        let mut tk = EventRegistrationToken::default();
        let _ = wv.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let u = texto_de(|p| args.Uri(p));
                    let mut nav = 0u64;
                    let _ = args.NavigationId(&mut nav);
                    ultima_navegacao().insert(id, nav);
                    // a página de erro do Safari (NavigateToString) fica no endereço que falhou
                    if u.starts_with("data:") && paginas_com_erro().contains_key(&id) {
                        return Ok(());
                    }
                    paginas_com_erro().remove(&id);
                    crate::log(&format!("aba {id}: navegando para {}", dados::para_log(&u, a().privado)));
                    postar(Ev::Navegando(id, u));
                }
                Ok(())
            })),
            &mut tk,
        );
        let _ = wv.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |w, _| {
                if let Some(w) = w {
                    let fonte = texto_de(|p| w.Source(p));
                    // na página de erro, o campo de endereço continua mostrando o endereço que falhou
                    let fonte = match paginas_com_erro().get(&id) {
                        Some(u) if !fonte.starts_with("http") => u.clone(),
                        _ => fonte,
                    };
                    postar(Ev::Fonte(id, fonte));
                }
                Ok(())
            })),
            &mut tk,
        );
        let _ = wv.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |w, _| {
                if let Some(w) = w {
                    postar(Ev::Titulo(id, texto_de(|p| w.DocumentTitle(p))));
                }
                Ok(())
            })),
            &mut tk,
        );
        let _ = wv.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |w, _| {
                if let Some(w) = w {
                    let (mut b, mut f) = (BOOL(0), BOOL(0));
                    let _ = w.CanGoBack(&mut b);
                    let _ = w.CanGoForward(&mut f);
                    postar(Ev::Historico(id, b.as_bool(), f.as_bool()));
                }
                Ok(())
            })),
            &mut tk,
        );
        let _ = wv.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |w, args| {
                let mut ok = BOOL(1);
                if let Some(args) = &args {
                    let _ = args.IsSuccess(&mut ok);
                }
                {
                    let mut st = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                    let mut nav = 0u64;
                    let mut http = 0i32;
                    if let Some(args) = &args {
                        let _ = args.WebErrorStatus(&mut st);
                        let _ = args.NavigationId(&mut nav);
                        if let Ok(a2) = args.cast::<ICoreWebView2NavigationCompletedEventArgs2>() {
                            let _ = a2.HttpStatusCode(&mut http);
                        }
                    }
                    let fonte = w.as_ref().map(|w| texto_de(|p| w.Source(p))).unwrap_or_default();
                    crate::log(&format!("aba {id}: navegação terminou {} (erro {}, http {http}) em {}", if ok.as_bool() { "bem" } else { "MAL" }, st.0, dados::para_log(&fonte, a().privado)));
                    // a página de erro do motor (com o desenho do Edge) nunca aparece: no lugar, a do Safari. Não
                    // para navegações trocadas por outra (a página foi para outro endereço) nem canceladas
                    let atual = ultima_navegacao().get(&id).copied().unwrap_or(nav) == nav;
                    let cancelada = st == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED || st == COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED;
                    if !ok.as_bool() && atual && !cancelada && fonte.starts_with("http") {
                        if let Some(w) = &w {
                            pagina_de_erro(id, w, &fonte, st, http);
                        }
                    }
                }
                postar(Ev::Concluido(id, ok.as_bool()));
                if let Some(w) = w {
                    cor_da_pagina(id, &w);
                }
                Ok(())
            })),
            &mut tk,
        );
        let _ = wv.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let u = texto_de(|p| args.Uri(p));
                    let _ = args.SetHandled(true);
                    // Ajustes > Segurança > Bloquear janelas pop-up: só abre o que a pessoa pediu (clique)
                    let mut pediu = BOOL(1);
                    let _ = args.IsUserInitiated(&mut pediu);
                    if a().ajustes.bloquear_popups && !pediu.as_bool() {
                        postar(Ev::PopupBloqueado(u));
                    } else {
                        // a janela nova fica ligada à página que a abriu (SetNewWindow, quando o motor da aba nova
                        // estiver pronto): anúncios e logins abrem uma janela em branco e só depois mandam ela para o
                        // endereço; abrindo só a URL inicial, a aba ficava em about:blank para sempre
                        if let Ok(adiar) = args.GetDeferral() {
                            JANELAS_PEDIDAS.with(|m| m.borrow_mut().push((id, args.clone(), adiar)));
                        }
                        postar(Ev::NovaJanela(u, id));
                    }
                }
                Ok(())
            })),
            &mut tk,
        );
        // o processo da página caiu (ou não abriu): vai para o log
        let _ = wv.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                let mut k = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                if let Some(args) = &args {
                    let _ = args.ProcessFailedKind(&mut k);
                }
                crate::log(&format!("aba {id}: processo do motor falhou (tipo {})", k.0));
                Ok(())
            })),
            &mut tk,
        );
        let _ = wv.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                postar(Ev::Fechar(id));
                Ok(())
            })),
            &mut tk,
        );
        if let Ok(w15) = wv.cast::<ICoreWebView2_15>() {
            let _ = w15.add_FaviconChanged(
                &FaviconChangedEventHandler::create(Box::new(move |w, _| {
                    if let Some(w) = w.and_then(|w| w.cast::<ICoreWebView2_15>().ok()) {
                        let _ = w.GetFavicon(
                            COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
                            &GetFaviconCompletedHandler::create(Box::new(move |hr, st| {
                                if let (true, Some(st)) = (hr.is_ok(), st) {
                                    if let Some(b) = ler_stream(&st) {
                                        postar(Ev::Icone(id, b));
                                    }
                                }
                                Ok(())
                            })),
                        );
                    }
                    Ok(())
                })),
                &mut tk,
            );
        }
        // permissões (câmera, microfone, localização, notificações...): a decisão fica guardada por site
        let _ = wv.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let u = texto_de(|p| args.Uri(p));
                let dom = dados::dominio(&u);
                let mut k = COREWEBVIEW2_PERMISSION_KIND::default();
                let _ = args.PermissionKind(&mut k);
                let tipo = tipo_permissao(k);
                if let Some(sim) = dados::permissao(&dom, tipo) {
                    let _ = args.SetState(if sim { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY });
                    return Ok(());
                }
                if let Ok(adiar) = args.GetDeferral() {
                    postar(Ev::Permissao(Box::new(PedidoPermissao { args: args.clone(), adiar, dominio: dom, tipo: tipo.to_string() })));
                }
                Ok(())
            })),
            &mut tk,
        );
        // botão direito: o nosso menu (o do motor tem a cara do Edge)
        if let Ok(w11) = wv.cast::<ICoreWebView2_11>() {
            let _ = w11.add_ContextMenuRequested(
                &ContextMenuRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let Ok(lista) = args.MenuItems() else { return Ok(()) };
                    let Ok(adiar) = args.GetDeferral() else { return Ok(()) };
                    let _ = args.SetHandled(true);
                    let itens = ler_itens(&lista, 0);
                    let mut p = POINT::default();
                    let _ = args.Location(&mut p);
                    // a posição vem na página: soma onde a página está na janela
                    let mut b = RECT::default();
                    if let Some(c) = a().aba(id).and_then(|t| t.ctl.clone()) {
                        let _ = c.Bounds(&mut b);
                    }
                    let mut tela = POINT { x: b.left + p.x, y: b.top + p.y };
                    let _ = comum::windows::Win32::Graphics::Gdi::ClientToScreen(a().hwnd, &mut tela);
                    postar(Ev::Menu(Box::new(PedidoMenu { args, adiar, itens, x: tela.x, y: tela.y })));
                    Ok(())
                })),
                &mut tk,
            );
        }
        // som: o alto-falante na aba e no campo (clicar deixa a aba muda)
        if let Ok(w8) = wv.cast::<ICoreWebView2_8>() {
            let som = move |w: Option<ICoreWebView2>| {
                if let Some(w8) = w.and_then(|w| w.cast::<ICoreWebView2_8>().ok()) {
                    let (mut t, mut m) = (BOOL(0), BOOL(0));
                    let _ = w8.IsDocumentPlayingAudio(&mut t);
                    let _ = w8.IsMuted(&mut m);
                    postar(Ev::Som(id, t.as_bool(), m.as_bool()));
                }
            };
            let _ = w8.add_IsDocumentPlayingAudioChanged(
                &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |w, _| {
                    som(w);
                    Ok(())
                })),
                &mut tk,
            );
            let _ = w8.add_IsMutedChanged(
                &IsMutedChangedEventHandler::create(Box::new(move |w, _| {
                    som(w);
                    Ok(())
                })),
                &mut tk,
            );
        }
        // vídeo em tela cheia (YouTube etc.): a página cobre o monitor inteiro
        let _ = wv.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |w, _| {
                if let Some(w) = w {
                    let mut b = BOOL(0);
                    let _ = w.ContainsFullScreenElement(&mut b);
                    postar(Ev::TelaCheia(id, b.as_bool()));
                }
                Ok(())
            })),
            &mut tk,
        );
        // downloads: a nossa lista (o botão da barra), sem o painel do Edge
        if let Ok(w4) = wv.cast::<ICoreWebView2_4>() {
            let _ = w4.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let _ = args.SetHandled(true);
                        let mut caminho = texto_de(|p| args.ResultFilePath(p));
                        // Ajustes > Geral: a pasta dos downloads e "perguntar onde salvar"
                        if a().ajustes.perguntar_download {
                            if let Ok(adiar) = args.GetDeferral() {
                                postar(Ev::PerguntarDownload(Box::new(PedidoDownload { args: args.clone(), adiar, sugerido: caminho })));
                                return Ok(());
                            }
                        }
                        let pasta = a().ajustes.pasta_downloads.clone();
                        if !pasta.is_empty() && std::path::Path::new(&pasta).is_dir() {
                            if let Some(nome) = std::path::Path::new(&caminho).file_name() {
                                let novo = std::path::Path::new(&pasta).join(nome).to_string_lossy().into_owned();
                                let w_ = wz(&novo);
                                if args.SetResultFilePath(pc(&w_)).is_ok() {
                                    caminho = novo;
                                }
                            }
                        }
                        if let Ok(op) = args.DownloadOperation() {
                            a().downloads.push(crate::Download { op: Some(op), caminho, recebido: 0, total: 0, estado: 0, pausado: false });
                            postar(Ev::Download);
                        }
                    }
                    Ok(())
                })),
                &mut tk,
            );
        }
        // rastreadores conhecidos: bloqueados e contados no Relatório de Privacidade
        if a().ajustes.bloquear_rastreadores {
            for r in dados::RASTREADORES {
                let f = wz(&format!("*://*.{r}/*"));
                let _ = wv.AddWebResourceRequestedFilter(pc(&f), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
                let f = wz(&format!("*://{r}/*"));
                let _ = wv.AddWebResourceRequestedFilter(pc(&f), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
            }
            let _ = wv.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    // nunca uma página inteira: o clique num anúncio passa pelo googleadservices.com (o redirecionamento
                    // do clique) e o 403 virava a página de erro no lugar do site do anunciante. Só os pedidos de
                    // dentro da página (scripts, imagens, pings) são bloqueados
                    let mut ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                    let _ = args.ResourceContext(&mut ctx);
                    if ctx == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT {
                        return Ok(());
                    }
                    let Ok(req) = args.Request() else { return Ok(()) };
                    let u = texto_de(|p| req.Uri(p));
                    if !u.starts_with("http") {
                        return Ok(());
                    }
                    let pagina = a().aba(id).map(|t| t.url.clone()).unwrap_or_default();
                    let Some(r) = dados::rastreador_de(&u).map(str::to_string) else { return Ok(()) };
                    crate::log(&format!("aba {id}: rastreador bloqueado {} (página {})", dados::para_log(&u, a().privado), dados::para_log(&pagina, a().privado)));
                    if let Some(env) = a().env.clone() {
                        let frase = wz("Blocked");
                        let cab = wz("");
                        if let Ok(resp) = env.CreateWebResourceResponse(None, 403, pc(&frase), pc(&cab)) {
                            let _ = args.SetResponse(&resp);
                        }
                    }
                    if !a().privado {
                        dados::anotar_rastreador(&r, &dados::dominio(&pagina));
                    }
                    Ok(())
                })),
                &mut tk,
            );
        }
        // Tela dividida: clicar numa página faz dela a atual
        let _ = ctl.add_GotFocus(
            &FocusChangedEventHandler::create(Box::new(move |_, _| {
                postar(Ev::Foco(id));
                Ok(())
            })),
            &mut tk,
        );
        let _ = ctl.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                let _ = args.KeyEventKind(&mut kind);
                if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
                    return Ok(());
                }
                let mut vk = 0u32;
                let _ = args.VirtualKey(&mut vk);
                if let Some(cmd) = crate::atalho(vk as u16) {
                    let _ = args.SetHandled(true);
                    let _ = PostMessageW(a().hwnd, WM_CMD, WPARAM(cmd as usize), LPARAM(0));
                }
                Ok(())
            })),
            &mut tk,
        );
        let z = a().ajustes.zoom;
        let _ = ctl.SetZoomFactor(z);
        let _ = ctl.SetIsVisible(false);
    }
    aplicar_perfil(&wv);
    let z = a_zoom();
    let Some(pend) = a().aba_mut(id).map(|t| {
        t.ctl = Some(ctl.clone());
        t.wv = Some(wv.clone());
        t.criando = false;
        t.zoom = z;
        t.pendente.take()
    }) else {
        fechar(&ctl);
        return;
    };
    crate::medir("controlador criado");
    // aberta por window.open: o motor desta aba é a janela nova da página de origem (ela navega sozinha)
    let pedido = JANELAS_DA_ABA.with(|m| {
        let mut m = m.borrow_mut();
        let i = m.iter().position(|(n, _, _)| *n == id)?;
        Some(m.remove(i))
    });
    let ligada = pedido.is_some_and(|(_, args, d)| unsafe {
        let ok = args.SetNewWindow(&wv).is_ok();
        let _ = d.Complete();
        ok
    });
    if let (Some(u), false) = (pend, ligada) {
        navegar_wv(&wv, &u);
    }
    // o perfil do motor existe: as extensões (as da fila e a lista)
    crate::extensoes::carregar();
    postar(Ev::Pronto);
}
fn a_zoom() -> f64 {
    a().ajustes.zoom
}

pub fn navegar_wv(wv: &ICoreWebView2, url: &str) {
    let u = wz(url);
    unsafe {
        let _ = wv.Navigate(pc(&u));
    }
}

pub fn ler_stream(st: &IStream) -> Option<Vec<u8>> {
    unsafe {
        let _ = st.Seek(0, STREAM_SEEK_SET, None);
        let mut out = Vec::new();
        let mut buf = [0u8; 16384];
        loop {
            let mut n = 0u32;
            let hr = st.Read(buf.as_mut_ptr() as *mut _, buf.len() as u32, Some(&mut n));
            if n > 0 {
                out.extend_from_slice(&buf[..n as usize]);
            }
            if hr.is_err() || n == 0 {
                break;
            }
        }
        (!out.is_empty()).then_some(out)
    }
}

/// roda um script; o resultado (JSON) vai para `f`
pub fn script(wv: &ICoreWebView2, js: &str, f: impl FnOnce(String) + 'static) {
    let j = wz(js);
    let h = ExecuteScriptCompletedHandler::create(Box::new(move |hr, r| {
        if hr.is_ok() {
            f(r);
        }
        Ok(())
    }));
    unsafe {
        let _ = wv.ExecuteScript(pc(&j), &h);
    }
}

/// a cor de fundo da página (Safari 26: do html/body ou do que está fixo no alto), para tingir a barra
pub fn cor_da_pagina(id: u32, wv: &ICoreWebView2) {
    const JS: &str = r#"(function(){function c(e){if(!e)return'';var s=getComputedStyle(e).backgroundColor;return(s&&s!=='rgba(0, 0, 0, 0)'&&s!=='transparent')?s:'';}
var t=document.elementFromPoint(Math.max(1,innerWidth/2),2);var r='';
for(var e=t;e&&!r;e=e.parentElement){r=c(e);}
if(!r)r=c(document.body)||c(document.documentElement);
var m=document.querySelector('meta[name="theme-color"]');return r||(m?m.content:'');})()"#;
    script(wv, JS, move |r| postar(Ev::Cor(id, r.trim_matches('"').to_string())));
}

/// Buscar na página: window.find e a contagem pelo texto (o WebView2 desta versão não tem a API de busca)
pub fn buscar(wv: &ICoreWebView2, termo: &str, voltar: bool, novo: bool) {
    // o termo vira uma string JS pelo serde (aspas, barras, \r e qualquer outro caractere colado)
    let t = serde_json::to_string(&termo.replace(['\r', '\n'], " ")).unwrap_or_else(|_| "\"\"".into());
    let js = format!(
        r#"(function(){{var q={t};if(!q){{getSelection().removeAllRanges();return [0,0];}}
var tx=(document.body&&document.body.innerText||'').toLowerCase(),n=0,p=0,ql=q.toLowerCase();while((p=tx.indexOf(ql,p))>=0){{n++;p+=ql.length;}}
if({novo}){{getSelection().removeAllRanges();window.__sfI=0;}}
var ok=window.find(q,false,{voltar},true,false,false,false);
window.__sfI=ok?(((window.__sfI||0)+({voltar}?-1:1)+n-1)%Math.max(n,1))+1:0;if({novo}&&ok)window.__sfI=1;
return [n,window.__sfI];}})()"#
    );
    script(wv, &js, move |r| {
        let v: Vec<i32> = r.trim_matches(['[', ']']).split(',').filter_map(|x| x.trim().parse().ok()).collect();
        postar(Ev::Busca(*v.first().unwrap_or(&0), *v.get(1).unwrap_or(&0)));
    });
}

/// Leitor: o artigo limpo, na tipografia do Leitor do Safari (liga e desliga)
pub fn leitor(wv: &ICoreWebView2, ligar: bool, escuro: bool) {
    if !ligar {
        script(wv, "(function(){speechSynthesis.cancel();var d=document.getElementById('__wacos_leitor');if(d){d.remove();document.documentElement.style.overflow='';}})()", |_| {});
        return;
    }
    // o tema do Leitor (Safari: branco, sépia, cinza, preto; automático segue o modo escuro)
    let tema = match a().ajustes.leitor_tema.as_str() {
        "auto" => if escuro { "preto" } else { "branco" },
        t => t,
    };
    let (bg, fg, sub) = match tema {
        "sepia" => ("#f8f1e3", "#4f321c", "#8b6e55"),
        "cinza" => ("#4a4a4d", "#d8d8da", "#a9a9ad"),
        "preto" => ("#121212", "#d6d6d6", "#8e8e93"),
        _ => ("#ffffff", "#1d1d1f", "#6e6e73"),
    };
    let fonte = match a().ajustes.leitor_fonte.as_str() {
        "newyork" => "'New York','Iowan Old Style',Georgia,serif",
        "georgia" => "Georgia,serif",
        "palatino" => "'Palatino Linotype',Palatino,serif",
        _ => "-apple-system,'SF Pro Text','Segoe UI Variable Text','Segoe UI',sans-serif",
    };
    let tam = a().ajustes.leitor_tam.clamp(14, 36);
    let js = format!(
        r#"(function(){{var old=document.getElementById('__wacos_leitor');if(old)old.remove();
function score(e){{var t=e.innerText||'';return t.length+e.querySelectorAll('p').length*120;}}
var cand=[].slice.call(document.querySelectorAll('article,main,[role=main],.post,.entry-content,.article,#content,.content'));
if(!cand.length)cand=[document.body];var best=cand[0];cand.forEach(function(c){{if(score(c)>score(best))best=c;}});
var c=best.cloneNode(true);c.querySelectorAll('script,style,nav,aside,footer,form,iframe,button,svg,noscript,[aria-hidden=true],.ad,.ads,.share,.social,.comments').forEach(function(x){{x.remove();}});
var h=document.querySelector('h1');var t=h?h.innerText:document.title;
var d=document.createElement('div');d.id='__wacos_leitor';
d.style.cssText='position:fixed;inset:0;z-index:2147483647;overflow:auto;background:{bg};color:{fg};transition:background .25s,color .25s;';
d.innerHTML='<div style="max-width:{larg}px;margin:0 auto;padding:56px 28px 120px;font:{tam}px/1.6 {fonte}"><div style="color:{sub};font:15px -apple-system,\'Segoe UI\',sans-serif;margin-bottom:6px">'+location.hostname.replace(/^www\./,'')+'</div><h1 style="font:700 {tit}px/1.2 {fonte};margin:0 0 28px">'+t.replace(/</g,'&lt;')+'</h1><div id="__wl_c"></div></div>';
document.documentElement.appendChild(d);var body=d.querySelector('#__wl_c');body.appendChild(c);
c.querySelectorAll('h1').forEach(function(x){{if(x.innerText===t)x.remove();}});
c.querySelectorAll('*').forEach(function(x){{x.style.maxWidth='100%';x.style.background='transparent';x.style.color='inherit';x.style.position='static';x.style.float='none';x.style.fontFamily='inherit';}});
c.querySelectorAll('img').forEach(function(x){{x.style.height='auto';x.style.borderRadius='8px';}});
c.querySelectorAll('a').forEach(function(x){{x.style.color='#0a84ff';}});
document.documentElement.style.overflow='hidden';}})()"#,
        larg = 520 + tam * 8,
        tit = tam * 17 / 10,
    );
    script(wv, &js, |_| {});
}

/// Ouvir a Página: a voz do sistema lê o Leitor (ou a página); de novo para parar
pub fn ouvir(wv: &ICoreWebView2) {
    script(wv, "(function(){if(speechSynthesis.speaking){speechSynthesis.cancel();return;}var e=document.getElementById('__wacos_leitor')||document.querySelector('article,main,[role=main]')||document.body;var u=new SpeechSynthesisUtterance((e.innerText||'').slice(0,30000));u.lang=document.documentElement.lang||navigator.language;speechSynthesis.speak(u);})()", |_| {});
}

/// Picture in Picture e Visualizador de Vídeo: com gesto do usuário (DevTools), senão o Chromium recusa
pub fn video(wv: &ICoreWebView2, pip: bool) {
    let js = if pip {
        "(function(){var v=[].slice.call(document.querySelectorAll('video')).sort(function(a,b){return b.clientWidth*b.clientHeight-a.clientWidth*a.clientHeight;})[0];if(!v)return 'sem';if(document.pictureInPictureElement){document.exitPictureInPicture();return 'saiu';}v.requestPictureInPicture();return 'ok';})()"
    } else {
        "(function(){var v=[].slice.call(document.querySelectorAll('video')).sort(function(a,b){return b.clientWidth*b.clientHeight-a.clientWidth*a.clientHeight;})[0];if(!v)return 'sem';v.requestFullscreen();return 'ok';})()"
    };
    let json = serde_json::json!({ "expression": js, "userGesture": true }).to_string();
    cdp(wv, "Runtime.evaluate", &json);
}

/// Destaques: o resumo que a página dá dela mesma (descrição, autor, data) para o menu da página
pub fn destaques(wv: &ICoreWebView2, f: impl FnOnce(String) + 'static) {
    const JS: &str = r#"(function(){function m(n){var e=document.querySelector('meta[name="'+n+'"],meta[property="'+n+'"]');return e?e.content:'';}
var r=[m('og:description')||m('description'),m('author')||m('article:author'),m('article:published_time'),m('og:site_name')];
var a=document.querySelector('address');if(a)r.push(a.innerText.slice(0,160));return r.filter(function(x){return x;}).join('\n');})()"#;
    script(wv, JS, move |r| {
        let s = r.trim_matches('"').replace("\\n", "\n").replace("\\\"", "\"");
        f(s)
    });
}

/// a imagem da aba para a Visão Geral (e para o modo --foto, que não mostra a janela-filha)
pub fn capturar(id: u32, wv: &ICoreWebView2) {
    let m = wz("Page.captureScreenshot");
    let p = wz(r#"{"format":"png","fromSurface":true}"#);
    let h = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, json| {
        if hr.is_ok() {
            if let Some(i) = json.find("\"data\":\"") {
                let r = &json[i + 8..];
                let b64 = &r[..r.find('"').unwrap_or(r.len())];
                if let Some(png) = base64(b64) {
                    postar(Ev::Captura(id, png));
                }
            }
        }
        Ok(())
    }));
    unsafe {
        let _ = wv.CallDevToolsProtocolMethod(pc(&m), pc(&p), &h);
    }
}

fn base64(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let b: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=').collect();
    let mut out = Vec::with_capacity(b.len() * 3 / 4);
    for ch in b.chunks(4) {
        let mut n = 0u32;
        for (i, c) in ch.iter().enumerate() {
            n |= val(*c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if ch.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if ch.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// apaga o histórico e os dados dos sites do perfil (Limpar Histórico…)
pub fn limpar_dados() {
    let Some(wv) = a().abas.iter().find_map(|t| t.wv.clone()) else { return };
    unsafe {
        if let Ok(p) = wv.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()) {
            if let Ok(p2) = p.cast::<ICoreWebView2Profile2>() {
                let _ = p2.ClearBrowsingDataAll(&ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(()))));
            }
        }
    }
}

/// cookies e dados dos sites (ao fechar a última janela, com "Apagar ao fechar")
pub fn limpar_sites() {
    let Some(wv) = a().abas.iter().find_map(|t| t.wv.clone()) else { return };
    unsafe {
        if let Ok(p2) = wv.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()).and_then(|p| p.cast::<ICoreWebView2Profile2>()) {
            let kinds = COREWEBVIEW2_BROWSING_DATA_KINDS(COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE.0 | COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES.0);
            let _ = p2.ClearBrowsingData(kinds, &ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(()))));
        }
    }
}
/// os dados dos sites (cookies, cache, armazenamento) gravados a partir de `desde` (segundos desde 1970)
pub fn limpar_dados_desde(desde: i64) {
    let Some(wv) = a().abas.iter().find_map(|t| t.wv.clone()) else { return };
    unsafe {
        if let Ok(p) = wv.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()) {
            if let Ok(p2) = p.cast::<ICoreWebView2Profile2>() {
                let ate = dados::agora() as f64 + 60.0;
                let _ = p2.ClearBrowsingDataInTimeRange(COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_PROFILE, desde as f64, ate, &ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(()))));
            }
        }
    }
}

pub fn fechar(ctl: &ICoreWebView2Controller) {
    unsafe {
        let _ = ctl.Close();
    }
}

#[cfg(test)]
mod testes {
    #[test]
    fn b64() {
        assert_eq!(super::base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(super::base64("aGk=").unwrap(), b"hi");
    }
}

/// deixa a aba muda (ou devolve o som)
pub fn mudo(wv: &ICoreWebView2, m: bool) {
    if let Ok(w8) = wv.cast::<ICoreWebView2_8>() {
        unsafe {
            let _ = w8.SetIsMuted(BOOL::from(m));
        }
    }
}

/// Develop > Show Web Inspector
pub fn inspetor(wv: &ICoreWebView2) {
    unsafe {
        let _ = wv.OpenDevToolsWindow();
    }
}

/// File > Export as PDF…
pub fn exportar_pdf(wv: &ICoreWebView2, caminho: &str) {
    let Ok(w7) = wv.cast::<ICoreWebView2_7>() else {
        postar(Ev::Pdf(caminho.to_string(), false));
        return;
    };
    let c = caminho.to_string();
    let w_ = wz(caminho);
    let h = PrintToPdfCompletedHandler::create(Box::new(move |_hr, ok| {
        postar(Ev::Pdf(c, ok));
        Ok(())
    }));
    unsafe {
        if w7.PrintToPdf(pc(&w_), None, &h).is_err() {
            postar(Ev::Pdf(caminho.to_string(), false));
        }
    }
}

/// Develop > Empty Caches: só o cache (cookies e senhas ficam)
pub fn limpar_cache() {
    let Some(wv) = a().abas.iter().find_map(|t| t.wv.clone()) else { return };
    unsafe {
        if let Ok(p) = wv.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()) {
            if let Ok(p2) = p.cast::<ICoreWebView2Profile2>() {
                let k = COREWEBVIEW2_BROWSING_DATA_KINDS(COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE.0 | COREWEBVIEW2_BROWSING_DATA_KINDS_SERVICE_WORKERS.0 | COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE.0);
                let _ = p2.ClearBrowsingData(k, &ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(()))));
            }
        }
    }
}

/// um método do DevTools sem esperar resposta (testes)
pub fn cdp(wv: &ICoreWebView2, metodo: &str, json: &str) {
    let m = wz(metodo);
    let p = wz(json);
    let h = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
    unsafe {
        let _ = wv.CallDevToolsProtocolMethod(pc(&m), pc(&p), &h);
    }
}

/// um método do DevTools com a resposta (JSON)
pub fn cdp_resposta(wv: &ICoreWebView2, metodo: &str, json: &str, f: impl FnOnce(String) + 'static) {
    let m = wz(metodo);
    let p = wz(json);
    let h = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, r| {
        if hr.is_ok() {
            f(r);
        }
        Ok(())
    }));
    unsafe {
        let _ = wv.CallDevToolsProtocolMethod(pc(&m), pc(&p), &h);
    }
}

/// Lista de Leitura: guarda a página atual (MHTML) para ler offline; devolve o caminho por `f`
pub fn guardar_offline(wv: &ICoreWebView2, url: &str, f: impl FnOnce(String) + 'static) {
    // o começo do endereço (legível) e um código do endereço inteiro: dois artigos longos do mesmo site
    // tinham os mesmos 80 primeiros caracteres e um apagava a cópia do outro
    let mut h: u32 = 0x811c_9dc5;
    for b in url.bytes() {
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    let comeco: String = url.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).take(60).collect();
    let nome = format!("{comeco}_{h:08x}");
    let destino = dados::pasta_offline().join(format!("{nome}.mhtml"));
    cdp_resposta(wv, "Page.captureSnapshot", r#"{"format":"mhtml"}"#, move |r| {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&r) {
            if let Some(d) = v.get("data").and_then(|x| x.as_str()) {
                if std::fs::write(&destino, d).is_ok() {
                    f(destino.to_string_lossy().into_owned());
                }
            }
        }
    });
}

/// Ajustes > Preenchimento / Segurança: aplica em todas as abas abertas
pub fn aplicar_seguranca() {
    for t in &a().abas {
        let Some(wv) = &t.wv else { continue };
        unsafe {
            if let Ok(st) = wv.Settings() {
                let _ = st.SetIsScriptEnabled(a().ajustes.javascript);
                if let Ok(s4) = st.cast::<ICoreWebView2Settings4>() {
                    let _ = s4.SetIsPasswordAutosaveEnabled(false);
                    let _ = s4.SetIsGeneralAutofillEnabled(a().ajustes.autofill_geral);
                }
            }
        }
    }
}

/// Ajustes > Senhas: apaga as senhas (ou o resto do preenchimento) guardadas no perfil
pub fn limpar_senhas(senhas: bool) {
    let Some(wv) = a().abas.iter().find_map(|t| t.wv.clone()) else { return };
    unsafe {
        if let Ok(p) = wv.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()) {
            if let Ok(p2) = p.cast::<ICoreWebView2Profile2>() {
                let k = if senhas { COREWEBVIEW2_BROWSING_DATA_KINDS_PASSWORD_AUTOSAVE } else { COREWEBVIEW2_BROWSING_DATA_KINDS_GENERAL_AUTOFILL };
                let _ = p2.ClearBrowsingData(k, &ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(()))));
            }
        }
    }
}

/// claro/escuro mudou: as páginas recebem o novo prefers-color-scheme
pub fn esquema_de_cor(escuro: bool) {
    for t in &a().abas {
        let Some(wv) = &t.wv else { continue };
        unsafe {
            if let Ok(p) = wv.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()) {
                let _ = p.SetPreferredColorScheme(if escuro { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK } else { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT });
            }
        }
        if let Some(c) = &t.ctl {
            if let Ok(c2) = c.cast::<ICoreWebView2Controller2>() {
                let bg = crate::ui::fundo_pagina();
                unsafe {
                    let _ = c2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 255, R: (bg.r * 255.0) as u8, G: (bg.g * 255.0) as u8, B: (bg.b * 255.0) as u8 });
                }
            }
        }
    }
}
