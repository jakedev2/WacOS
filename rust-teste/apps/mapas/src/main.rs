//! Mapas: o Apple Maps da web (https://maps.apple.com) dentro de uma janela do WacOS, com a cara do Maps do macOS.
//! O WebView2 ocupa a janela inteira, como o mapa de ponta a ponta do Mac. No Tahoe e no Golden Gate a janela tem a
//! barra unificada (prop WacOSBarraUnificada = 52): a WacOSWindow.dll desenha os semáforos numa janela em camadas por
//! cima do mapa e recebe o clique neles; a página deixa os primeiros 84 x 52 pt livres e marca a área de arrastar com
//! `app-region: drag` (WebView2 com IsNonClientRegionSupportEnabled).
//! O que muda na página (pagina.js, injetado antes do script do site): a barra lateral do Mac (vidro, busca, Lugares,
//! Recentes, Termos), o cartão do site flutuando ao lado dela, os botões do mapa numa coluna no alto à direita e o
//! tempo do centro do mapa no canto. Fixados, Lugares Salvos e Recentes ficam no localStorage do perfil do app.
//! Cookies e dados do site em %LOCALAPPDATA%\WacOS\Maps.
//! --foto <png>: a janela fica escondida; quando o mapa termina de carregar, o CapturePreview do WebView2 vira a foto
//! (sem os semáforos, que são da DLL). --url <endereço da apple.com>: abre nele.
#![windows_subsystem = "windows"]

use comum::app2d::{self, *};
use comum::windows::core::{Interface, PCWSTR, PWSTR};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::{SHCreateStreamOnFileEx, SetWindowSubclass};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;

const URL: &str = "https://maps.apple.com/";
const URL_FOTO: &str = "https://maps.apple.com/?center=37.7955,-122.4130&span=0.06,0.08";
const WM_FOTO: u32 = WM_APP + 90;
const PAGINA: &str = include_str!("pagina.js");

#[derive(Default)]
struct App {
    controller: Option<ICoreWebView2Controller>,
    web: Option<ICoreWebView2>,
    carregou: bool,
    erro: String,
    tf: Option<IDWriteTextFormat>,
    foto_png: Option<std::path::PathBuf>,
    foto_bmp: Option<ID2D1Bitmap>,
    foto_pedida: bool,
}
static A: Global<Option<App>> = Global::new(None);
fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}

// ---------------------------------------------------------------- a página
fn js_str(t: &str) -> String {
    let mut o = String::from("\"");
    for c in t.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => o.push(' '),
            c if (c as u32) < 0x20 => {}
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// window.__wacos: o tema (layout da lateral), se há semáforos por cima e os textos na língua do WacOS
fn config() -> String {
    // --modo tahoe|golden|plano: teste do layout de outro tema sem mexer no ajustes.txt
    let teste = arg_valor("--modo").filter(|m| ["tahoe", "golden", "plano"].contains(&m.as_str()));
    let modo = if let Some(m) = teste.as_deref() {
        m
    } else if semaforo::liquid() {
        if semaforo::aqua() {
            "golden"
        } else {
            "tahoe"
        }
    } else {
        "plano"
    };
    let textos = [
        "Lugares", "Fixados", "Lugares Salvos", "Guias", "Rotas", "Recentes", "Limpar Recentes", "Termos e Condições", "Buscar no Mapas",
        "Ocultar Barra Lateral", "Mostrar Barra Lateral", "Fixar", "Salvar", "IQA", "Relatar um Problema", "Conta", "Relatórios", "Ajustes", "Tipo de Mapa", "Mostrar o Tempo",
        "Fixe um lugar no cartão dele para vê-lo aqui.", "Salve um lugar no cartão dele para vê-lo aqui.",
    ];
    let t: Vec<String> = textos.iter().map(|k| format!("{}:{}", js_str(k), js_str(&tr(k)))).collect();
    let f = comum::temperatura::fahrenheit(comum::ajustes::ler_padrao().get("temperatura").map(String::as_str).unwrap_or("auto"));
    // --foto: a janela não tem a DLL, mas a foto mostra o espaço dos semáforos como na janela de verdade
    let luzes = bar() > 0.0 || (app2d::modo_foto() && if teste.is_some() { modo != "plano" } else { semaforo::liquid() });
    // semaforos_direita=1: os três botões da DLL ficam no canto direito da barra (a página não deixa nada ali)
    let dir = semaforo::direita();
    let (nome, email, foto) = conta();
    format!(
        "window.__wacos={{modo:{},luzes:{},dir:{},fahrenheit:{},exemplo:{},conta:{{nome:{},email:{},foto:{}}},t:{{{}}}}};\n",
        js_str(modo),
        luzes,
        dir,
        f,
        app2d::modo_foto(),
        js_str(&nome),
        js_str(&email),
        js_str(&foto),
        t.join(",")
    )
}

// ---------------------------------------------------------------- a conta (o cartão do perfil, como a conta Apple no Mac)
/// nome completo, e-mail da conta Microsoft (se houver) e a foto da conta como data: (tudo local; nada sai do PC)
fn conta() -> (String, String, String) {
    use comum::windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};
    use comum::windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use comum::windows::Win32::Security::*;
    use comum::windows::Win32::System::Registry::*;
    use comum::windows::Win32::System::Threading::*;
    if app2d::modo_foto() {
        // as fotos (vídeo, guia): o perfil de exemplo, com a inicial num círculo colorido no lugar da foto da conta
        let svg = "data:image/svg+xml;base64,".to_string()
            + &base64(b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 64 64'><circle cx='32' cy='32' r='32' fill='#598ffa'/><text x='32' y='43' text-anchor='middle' font-family='Segoe UI,Arial' font-weight='600' font-size='30' fill='#fff'>A</text></svg>");
        return ("Alex".into(), String::new(), svg);
    }
    unsafe {
        let mut b = [0u16; 256];
        let mut n = 256u32;
        let mut nome = if GetUserNameExW(NameDisplay, PWSTR(b.as_mut_ptr()), &mut n).as_bool() && b[0] != 0 { from_w(&b) } else { String::new() };
        if nome.is_empty() {
            nome = std::env::var("USERNAME").unwrap_or_default();
        }
        // conta Microsoft: o e-mail é o nome da subchave em IdentityCRL\UserExtendedProperties
        let mut email = String::new();
        let k = wz("Software\\Microsoft\\IdentityCRL\\UserExtendedProperties");
        let mut hk = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, pc(&k), 0, KEY_READ, &mut hk).is_ok() {
            let mut nb = [0u16; 256];
            let mut nl = 256u32;
            if RegEnumKeyExW(hk, 0, PWSTR(nb.as_mut_ptr()), &mut nl, None, PWSTR::null(), None, None).is_ok() {
                let e = from_w(&nb[..nl as usize]);
                if e.contains('@') {
                    email = e;
                }
            }
            let _ = RegCloseKey(hk);
        }
        // a foto: a mesma do Ajustes e da App Store (HKLM\...\AccountPicture\Users\<SID>)
        let mut foto = String::new();
        let mut tok = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).is_ok() {
            let mut buf = [0u8; 256];
            let mut tam = 0u32;
            if GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as *mut _), 256, &mut tam).is_ok() {
                let tu = &*(buf.as_ptr() as *const TOKEN_USER);
                let mut sid = PWSTR::null();
                if ConvertSidToStringSidW(tu.User.Sid, &mut sid).is_ok() {
                    let key = wz(&format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AccountPicture\\Users\\{}", sid.to_string().unwrap_or_default()));
                    for img in ["Image240", "Image192", "Image448", "Image208"] {
                        let v = wz(img);
                        let mut pb = [0u16; 520];
                        let mut pl = (pb.len() * 2) as u32;
                        if RegGetValueW(HKEY_LOCAL_MACHINE, pc(&key), pc(&v), RRF_RT_REG_SZ, None, Some(pb.as_mut_ptr() as *mut _), Some(&mut pl)).is_ok() {
                            if let Ok(bytes) = std::fs::read(from_w(&pb)) {
                                if bytes.len() < 400_000 {
                                    let mime = if bytes.starts_with(&[0x89, b'P']) { "image/png" } else if bytes.starts_with(b"BM") { "image/bmp" } else { "image/jpeg" };
                                    foto = format!("data:{mime};base64,{}", base64(&bytes));
                                    break;
                                }
                            }
                        }
                    }
                    let _ = LocalFree(HLOCAL(sid.0 as *mut _));
                }
            }
            let _ = CloseHandle(tok);
        }
        (nome, email, foto)
    }
}

fn base64(d: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(d.len() * 4 / 3 + 4);
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        o.push(T[(n >> 18) as usize & 63] as char);
        o.push(T[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    o
}

fn script(js: &str) {
    let Some(w) = a().web.clone() else { return };
    let s = wz(js);
    let h = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
    unsafe {
        let _ = w.ExecuteScript(pc(&s), &h);
    }
}

fn tema_pagina() {
    let Some(w) = a().web.clone() else { return };
    unsafe {
        if let Ok(w13) = w.cast::<ICoreWebView2_13>() {
            if let Ok(p) = w13.Profile() {
                let _ = p.SetPreferredColorScheme(if dark() { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK } else { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT });
            }
        }
    }
}

fn ajustar() {
    let Some(c) = a().controller.clone() else { return };
    unsafe {
        let mut r = RECT::default();
        let _ = GetClientRect(wnd(), &mut r);
        let _ = c.SetBounds(r);
    }
}

fn mesmo_site(url: &str) -> bool {
    let u = url.to_lowercase();
    let resto = u.strip_prefix("https://").unwrap_or("");
    let host = resto.split(['/', '?', '#']).next().unwrap_or("");
    host == "apple.com" || host.ends_with(".apple.com") || u.starts_with("about:") || u.starts_with("data:") || u.starts_with("blob:")
}

const SEM_WEBVIEW2: &str = "O Mapas precisa do WebView2 Runtime da Microsoft. Instale-o em go.microsoft.com/fwlink/p/?LinkId=2124703 e abra o app de novo.";

fn foto_perfil() -> Option<std::path::PathBuf> {
    app2d::modo_foto().then(|| std::env::temp_dir().join(format!("wacos-mapas-perfil-{}", std::process::id())))
}
fn criar_web(h: HWND) {
    // a foto usa um perfil temporário (apagado no fim): não lê os Recentes da pessoa nem grava no perfil dela
    let pasta = match foto_perfil() {
        Some(p) => p,
        None => std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("WacOS").join("Maps"),
    };
    let _ = std::fs::create_dir_all(&pasta);
    let dados = wz(&pasta.to_string_lossy());
    let opts = CoreWebView2EnvironmentOptions::default();
    unsafe {
        opts.set_language(comum::idioma::INFO[comum::idioma::current()].locale.to_string());
        // "Animações líquidas": rolagem suave e elástico do Chromium nos painéis do mapa (o mapa já tem inércia própria)
        let liq = comum::liquido::ligado() && !comum::liquido::reduzir_movimento();
        opts.set_additional_browser_arguments(if liq { "--disable-features=msSmartScreenProtection,Translate --enable-smooth-scrolling --enable-features=ElasticOverscroll".to_string() } else { "--disable-features=msSmartScreenProtection,Translate".to_string() });
    }
    let hw = h.0 as isize;
    let pronto = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |res, env| {
        let h = HWND(hw as *mut _);
        let Some(env) = env.filter(|_| res.is_ok()) else {
            a().erro = tr(SEM_WEBVIEW2);
            invalidate();
            return Ok(());
        };
        let feito = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |res, c| {
            let Some(c) = c.filter(|_| res.is_ok()) else {
                a().erro = tr("Não foi possível abrir o mapa.");
                invalidate();
                return Ok(());
            };
            unsafe { configurar(c) }
        }));
        unsafe { env.CreateCoreWebView2Controller(h, &feito) }
    }));
    let r = unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), pc(&dados), &ICoreWebView2EnvironmentOptions::from(opts), &pronto) };
    if r.is_err() {
        a().erro = tr(SEM_WEBVIEW2);
        invalidate();
    }
}

fn uri_de(f: impl FnOnce(&mut PWSTR) -> comum::windows::core::Result<()>) -> Option<String> {
    let mut u = PWSTR::null();
    f(&mut u).ok()?;
    Some(take_pwstr(u))
}

unsafe fn configurar(c: ICoreWebView2Controller) -> comum::windows::core::Result<()> {
    let w = c.CoreWebView2()?;
    if let Ok(c2) = c.cast::<ICoreWebView2Controller2>() {
        // o fundo antes da página pintar: a cor da janela (sem o clarão branco no escuro)
        let k = if dark() { 30 } else { 242 };
        let _ = c2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 255, R: k, G: k, B: k });
    }
    if let Ok(s) = w.Settings() {
        let _ = s.SetAreDevToolsEnabled(tem_arg("--devtools"));
        let _ = s.SetIsStatusBarEnabled(false);
        let _ = s.SetAreDefaultContextMenusEnabled(tem_arg("--devtools"));
        let _ = s.SetIsZoomControlEnabled(false);
        let _ = s.SetIsBuiltInErrorPageEnabled(true);
        if let Ok(s3) = s.cast::<ICoreWebView2Settings3>() {
            let _ = s3.SetAreBrowserAcceleratorKeysEnabled(false);
        }
        if let Ok(s4) = s.cast::<ICoreWebView2Settings4>() {
            let _ = s4.SetIsGeneralAutofillEnabled(false);
            let _ = s4.SetIsPasswordAutosaveEnabled(false);
        }
        if let Ok(s5) = s.cast::<ICoreWebView2Settings5>() {
            // a pinça do touchpad vai para o mapa, não para o zoom da página
            let _ = s5.SetIsPinchZoomEnabled(false);
        }
        if let Ok(s6) = s.cast::<ICoreWebView2Settings6>() {
            let _ = s6.SetIsSwipeNavigationEnabled(false);
        }
        if let Ok(s9) = s.cast::<ICoreWebView2Settings9>() {
            // app-region: drag na página vira barra de título (arrastar e clique duplo para ampliar)
            let _ = s9.SetIsNonClientRegionSupportEnabled(true);
        }
    }
    a().controller = Some(c.clone());
    a().web = Some(w.clone());
    tema_pagina();
    ajustar();
    let _ = c.SetIsVisible(true);
    let mut tok = Default::default();
    // links de fora da Apple (e janelas novas) abrem no navegador padrão
    let _ = w.add_NewWindowRequested(
        &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
            if let Some(args) = args {
                if let Some(url) = uri_de(|u| unsafe { args.Uri(u) }) {
                    if url.starts_with("http") {
                        shell_open(&url, None);
                    }
                }
                let _ = args.SetHandled(true);
            }
            Ok(())
        })),
        &mut tok,
    );
    let _ = w.add_NavigationStarting(
        &NavigationStartingEventHandler::create(Box::new(|_, args| {
            if let Some(args) = args {
                if let Some(url) = uri_de(|u| unsafe { args.Uri(u) }) {
                    if !mesmo_site(&url) {
                        let _ = args.SetCancel(true);
                        if url.starts_with("http") {
                            shell_open(&url, None);
                        }
                    }
                }
            }
            Ok(())
        })),
        &mut tok,
    );
    let _ = w.add_NavigationCompleted(
        &NavigationCompletedEventHandler::create(Box::new(|_, args| {
            let ok = args
                .map(|a_| {
                    let mut b = BOOL(0);
                    unsafe { a_.IsSuccess(&mut b) }.is_ok() && b.as_bool()
                })
                .unwrap_or(false);
            if ok && !a().carregou {
                a().carregou = true;
                if a().foto_png.is_some() {
                    // a página ainda baixa os ladrilhos do mapa e o tempo depois do "load"
                    let espera = arg_valor("--foto-espera").and_then(|v| v.parse().ok()).unwrap_or(7000u32);
                    unsafe {
                        SetTimer(wnd(), 77, espera, None);
                    }
                }
            }
            invalidate();
            Ok(())
        })),
        &mut tok,
    );
    // localização: só o próprio site, quando a pessoa toca em "Minha localização"
    let _ = w.add_PermissionRequested(
        &PermissionRequestedEventHandler::create(Box::new(|_, args| {
            if let Some(args) = args {
                let mut k = COREWEBVIEW2_PERMISSION_KIND::default();
                if unsafe { args.PermissionKind(&mut k) }.is_ok() && k == COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION {
                    if app2d::modo_foto() {
                        let _ = args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY); // a foto nunca mostra onde a pessoa está
                    } else if uri_de(|u| unsafe { args.Uri(u) }).is_some_and(|u| mesmo_site(&u)) {
                        let _ = args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW);
                    }
                }
            }
            Ok(())
        })),
        &mut tok,
    );
    // atalhos do app mesmo com o foco no mapa
    let _ = c.add_AcceleratorKeyPressed(
        &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
            let mut vk = 0u32;
            let _ = args.KeyEventKind(&mut kind);
            let _ = args.VirtualKey(&mut vk);
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
                return Ok(());
            }
            if atalho(vk) {
                let _ = args.SetHandled(true);
            }
            Ok(())
        })),
        &mut tok,
    );
    // o script entra antes de navegar: Navigate só depois que o AddScript terminou (senão a 1ª página vem sem ele)
    let s = wz(&(config() + PAGINA));
    let w2 = w.clone();
    let _ = w.AddScriptToExecuteOnDocumentCreated(
        pc(&s),
        &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, _| {
            // a foto abre em São Francisco (os Recentes de exemplo), nunca perto de onde a pessoa está
            let padrao = if app2d::modo_foto() { URL_FOTO } else { URL };
            let u = wz(&arg_valor("--url").filter(|u| mesmo_site(u)).unwrap_or_else(|| padrao.to_string()));
            unsafe { w2.Navigate(pc(&u)) }
        })),
    );
    Ok(())
}

/// Ctrl+W fecha, Ctrl+F busca, Ctrl+R recarrega, Ctrl+1/2/3 tipo de mapa, Ctrl+Alt+S barra lateral
fn atalho(vk: u32) -> bool {
    if !key_down(VK_CONTROL.0) {
        return false;
    }
    match vk {
        0x57 => unsafe {
            let _ = PostMessageW(wnd(), WM_CLOSE, WPARAM(0), LPARAM(0));
        },
        0x46 | 0x4C => script("wacos.focoBusca()"),
        0x52 => {
            if let Some(w) = a().web.clone() {
                unsafe {
                    let _ = w.Reload();
                }
            }
        }
        0x31..=0x33 => script(&format!("wacos.tipo({})", vk - 0x31)),
        0x53 if key_down(VK_MENU.0) => script("wacos.lateral()"),
        _ => return false,
    }
    true
}

// ---------------------------------------------------------------- --foto
fn foto_capturar() {
    let (Some(w), Some(png)) = (a().web.clone(), a().foto_png.clone()) else {
        foto_timer(10);
        return;
    };
    if a().foto_pedida {
        return;
    }
    a().foto_pedida = true;
    unsafe {
        let p = wz(&png.to_string_lossy());
        let Ok(st) = SHCreateStreamOnFileEx(pc(&p), (STGM_CREATE | STGM_WRITE).0, 0, true, None) else {
            foto_timer(10);
            return;
        };
        let st2 = st.clone();
        let feito = CapturePreviewCompletedHandler::create(Box::new(move |_| {
            drop(st2);
            let _ = PostMessageW(wnd(), WM_FOTO, WPARAM(0), LPARAM(0));
            Ok(())
        }));
        if w.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &st, &feito).is_err() {
            foto_timer(10);
        }
    }
}

// ---------------------------------------------------------------- desenho (só o que fica sob o WebView2)
fn paint() {
    if !begin_paint() {
        return;
    }
    let dark = dark();
    let sz = size();
    let cinza = if dark { rgb(152, 152, 157, 1.0) } else { rgb(134, 134, 139, 1.0) };
    clear(if dark { rgb(30, 30, 30, 1.0) } else { rgb(242, 242, 242, 1.0) });
    let corpo = rf(0.0, 0.0, sz.width, sz.height);
    let tf = a().tf.clone().unwrap();
    if let Some(p) = a().foto_png.clone().filter(|_| a().foto_pedida) {
        if a().foto_bmp.is_none() {
            a().foto_bmp = load_bitmap(&p);
        }
        if let Some(b) = &a().foto_bmp {
            unsafe {
                app2d::rt().DrawBitmap(b, Some(&corpo), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
        }
    } else if !a().erro.is_empty() {
        text(&a().erro.clone(), &tf, inflate(corpo, -60.0), cinza);
    } else if !a().carregou {
        text(&tr("Carregando…"), &tf, corpo, cinza);
    }
    end_paint();
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_PAINT => return wm_paint(h, paint),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                on_size(l);
                ajustar();
                if let Some(c) = a().controller.clone() {
                    let _ = c.SetIsVisible(w_.0 as u32 != SIZE_MINIMIZED);
                }
                return LRESULT(0);
            }
            WM_MOVE | WM_MOVING => {
                if let Some(c) = a().controller.clone() {
                    let _ = c.NotifyParentWindowPositionChanged();
                }
            }
            WM_DPICHANGED => {
                on_dpi(w_, l);
                ajustar();
                return LRESULT(0);
            }
            WM_SETTINGCHANGE => {
                tema_pagina();
                invalidate();
                return LRESULT(0);
            }
            WM_SETFOCUS => {
                if let Some(c) = a().controller.clone() {
                    let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                }
                return LRESULT(0);
            }
            WM_TIMER if w_.0 == 77 => {
                let _ = KillTimer(h, 77);
                foto_capturar();
                return LRESULT(0);
            }
            WM_FOTO => {
                foto_timer(10);
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                if atalho(w_.0 as u32) {
                    return LRESULT(0);
                }
            }
            WM_DESTROY => {
                if let Some(c) = a().controller.take() {
                    let _ = c.Close();
                }
                PostQuitMessage(0);
                return LRESULT(0);
            }
        // tema trocado nos Ajustes (comum::tema::avisar)
            _ if comum::tema::mudou(m) => {
                let _ = comum::windows::Win32::Graphics::Gdi::InvalidateRect(h, None, FALSE);
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w_, l)
    }
}

/// Tahoe sem Golden Gate: o Maps do macOS 26 também não tem barra de título (o mapa vai até o topo), então a janela
/// pede a barra unificada como no Golden Gate (o create_main só pede no aqua)
fn unificar_no_tahoe(h: HWND) {
    if bar() > 0.0 || app2d::modo_foto() || !semaforo::liquid() || semaforo::leopard() || !barramac::ligar() {
        return;
    }
    unsafe {
        app2d::s().bar = 52.0;
        let p = wz("WacOSBarraUnificada");
        let _ = SetPropW(h, pc(&p), HANDLE(52 as *mut _));
        let _ = SetWindowSubclass(h, Some(unified_sub), 0x55A1, 0);
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

fn main() {
    if !app2d::init() {
        std::process::exit(1);
    }
    // um Mapas só, como no Mac (dois processos na mesma pasta do WebView2 também não abririam o mapa)
    if !app2d::modo_foto() {
        if let Some(h) = find_window("WacOSMapsJanela") {
            unsafe {
                if IsIconic(h).as_bool() {
                    let _ = ShowWindow(h, SW_RESTORE);
                }
                let _ = SetForegroundWindow(h);
            }
            return;
        }
    }
    let foto_png = app2d::foto_path().map(|_| std::env::temp_dir().join(format!("wacos-mapas-{}.png", std::process::id())));
    *A.get() = Some(App { foto_png, ..Default::default() });
    a().tf = Some(fmt_full(14.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER, true, None));
    set_bar_wanted(52.0);
    let Some(h) = create_main("WacOSMapsJanela", &tr("Mapas"), proc_, 1180, 780) else { std::process::exit(1) };
    unificar_no_tahoe(h);
    show(h, SW_SHOWNORMAL);
    criar_web(h);
    if app2d::modo_foto() {
        // sem o mapa em 40 s (sem internet, sem WebView2), a foto sai assim mesmo
        unsafe {
            SetTimer(h, 77, 40_000, None);
        }
    }
    let code = unsafe {
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        0
    };
    // o WebView2 solta a foto temporária e os arquivos do perfil logo depois de fechar
    a().foto_bmp = None;
    a().web = None;
    if let Some(p) = &a().foto_png {
        for _ in 0..20 {
            if std::fs::remove_file(p).is_ok() || !p.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
    if let Some(p) = foto_perfil() {
        for _ in 0..20 {
            if std::fs::remove_dir_all(&p).is_ok() || !p.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
    std::process::exit(code);
}
