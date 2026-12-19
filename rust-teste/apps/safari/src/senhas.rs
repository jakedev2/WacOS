//! Senhas: o cofre do próprio Safari (o motor guarda as dele mas não deixa ler, listar nem exportar).
//!
//! - Arquivo `senhas.dat` no perfil, cifrado com o DPAPI (CryptProtectData: só a conta atual do Windows abre).
//! - Na página, um script avisa quando um formulário com senha é enviado (chrome.webview.postMessage); o Safari pergunta
//!   se guarda. Ao carregar uma página do mesmo site, preenche usuário e senha.
//! - Ajustes > Senhas mostra a lista só depois do Windows Hello (rosto, digital ou PIN) ou da senha da conta.
//! - Importar: o CSV que o Chrome, o Edge e o Firefox exportam (name,url,username,password). As senhas guardadas no
//!   próprio Chrome ficam com ele: desde o Chrome 127 elas são cifradas para o Chrome ("app-bound").
//! - Sincronizar entre PCs (sincronia.rs): cifradas com uma frase que o usuário digita (o DPAPI só vale neste PC).

use std::path::PathBuf;

use comum::windows::core::*;
use comum::windows::Foundation::IAsyncOperation;
use comum::windows::Security::Credentials::UI::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Security::Cryptography::*;
use comum::windows::Win32::Security::*;
use comum::windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use comum::windows::Win32::System::WinRT::IUserConsentVerifierInterop;
use comum::windows::Win32::System::WindowsProgramming::GetUserNameW;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::app2d::{self, *};
use comum::*;
use serde_json::{json, Value};

use crate::texto::t;
use crate::{a, dados};

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Senha {
    /// identidade estável (para sincronizar entre PCs sem duplicar)
    pub id: String,
    /// o site (domínio, sem "www.")
    pub site: String,
    pub usuario: String,
    pub senha: String,
    /// última mudança (segundos desde 1970)
    pub mudado: i64,
}

// ------------------------------------------------------------------ DPAPI
pub fn dpapi_cifrar(b: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let entrada = CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 };
        let mut saida = CRYPT_INTEGER_BLOB::default();
        CryptProtectData(&entrada, w!("Safari"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut saida).ok()?;
        let v = std::slice::from_raw_parts(saida.pbData, saida.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(saida.pbData as *mut _));
        Some(v)
    }
}
pub fn dpapi_abrir(b: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let entrada = CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 };
        let mut saida = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(&entrada, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut saida).ok()?;
        let v = std::slice::from_raw_parts(saida.pbData, saida.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(saida.pbData as *mut _));
        Some(v)
    }
}

// ------------------------------------------------------------------ o cofre
fn arquivo() -> PathBuf {
    dados::pasta_do_perfil().join("senhas.dat")
}
/// lido uma vez por janela (o arquivo é regravado a cada mudança)
static CACHE: Global<Option<Vec<Senha>>> = Global::new(None);

pub fn para_json(v: &[Senha]) -> Value {
    Value::Array(v.iter().map(|s| json!({ "id": s.id, "site": s.site, "usuario": s.usuario, "senha": s.senha, "mudado": s.mudado })).collect())
}
pub fn de_json(j: &Value) -> Vec<Senha> {
    let txt = |x: &Value, k: &str| x.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
    j.as_array()
        .map(|a_| {
            a_.iter()
                .map(|x| Senha { id: txt(x, "id"), site: txt(x, "site"), usuario: txt(x, "usuario"), senha: txt(x, "senha"), mudado: x.get("mudado").and_then(|v| v.as_i64()).unwrap_or(0) })
                .filter(|s| !s.site.is_empty() && !s.senha.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// a data do arquivo que o cache leu: o app Senhas grava o mesmo cofre, e uma mudança dele não pode ser desfeita
/// por um Safari que ficou aberto com a lista antiga
static CACHE_DATA: Global<Option<std::time::SystemTime>> = Global::new(None);
fn data_do_arquivo() -> Option<std::time::SystemTime> {
    std::fs::metadata(arquivo()).and_then(|m| m.modified()).ok()
}

pub fn todas() -> Vec<Senha> {
    if let Some(v) = CACHE.get().as_ref() {
        if *CACHE_DATA.get() == data_do_arquivo() {
            return v.clone();
        }
    }
    *CACHE_DATA.get() = data_do_arquivo();
    let v = std::fs::read(arquivo()).ok().and_then(|b| dpapi_abrir(&b)).and_then(|b| serde_json::from_slice::<Value>(&b).ok()).map(|j| de_json(&j)).unwrap_or_default();
    *CACHE.get() = Some(v.clone());
    v
}
pub fn gravar(v: &[Senha]) {
    *CACHE.get() = Some(v.to_vec());
    let txt = para_json(v).to_string();
    if let Some(c) = dpapi_cifrar(txt.as_bytes()) {
        let p = arquivo();
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, c).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
        *CACHE_DATA.get() = data_do_arquivo();
    }
}
/// outra janela (ou a sincronização) mudou o arquivo: lê de novo na próxima vez
pub fn esquecer_cache() {
    *CACHE.get() = None;
}
pub fn novo_id() -> String {
    let mut b = [0u8; 12];
    unsafe {
        let _ = BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG);
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}
/// guarda (ou troca a senha de) um usuário num site
pub fn guardar(site: &str, usuario: &str, senha: &str) {
    let mut v = todas();
    let agora = dados::agora();
    if let Some(s) = v.iter_mut().find(|s| s.site == site && s.usuario == usuario) {
        s.senha = senha.to_string();
        s.mudado = agora;
    } else {
        v.push(Senha { id: novo_id(), site: site.into(), usuario: usuario.into(), senha: senha.into(), mudado: agora });
    }
    gravar(&v);
}

// ------------------------------------------------------------------ na página
/// avisa o Safari quando um formulário com senha é enviado (o clique no botão, o Enter ou o submit)
pub const CAPTURA_JS: &str = r#"(()=>{if(window.__sfSenha)return;window.__sfSenha=1;
const pega=f=>{try{const ins=[...(f||document).querySelectorAll('input')];const p=ins.find(x=>x.type==='password'&&x.value);if(!p)return;
let u='';for(let k=ins.indexOf(p)-1;k>=0;k--){const x=ins[k];if(/^(text|email|tel|)$/.test(x.type)&&x.value){u=x.value;break}}
chrome.webview.postMessage(JSON.stringify({sf:'senha',u:u,p:p.value}))}catch(e){}};
addEventListener('submit',e=>pega(e.target),true);
addEventListener('click',e=>{const b=e.target&&e.target.closest&&e.target.closest('button,input[type=submit],[role=button]');if(b)pega(b.form||b.closest('form'))},true);
addEventListener('keydown',e=>{if(e.key==='Enter'&&e.target&&e.target.type==='password')pega(e.target.form)},true);})();"#;

/// a última senha que a página mandou (a mesma chega pelo clique e pelo submit: pergunta uma vez só)
static ULTIMA: Global<(String, String, String)> = Global::new((String::new(), String::new(), String::new()));

/// mensagem do CAPTURA_JS: `origem` é o endereço da página (o do motor, não o que a página diz)
pub fn mensagem(origem: &str, j: &Value) {
    if a().privado || !a().ajustes.autofill_senhas || !origem.starts_with("https://") && !origem.starts_with("http://") {
        return;
    }
    let site = dados::dominio(origem);
    let usuario = j.get("u").and_then(|v| v.as_str()).unwrap_or_default().trim().to_string();
    let senha = j.get("p").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    if site.is_empty() || senha.is_empty() || senha.len() > 512 || usuario.len() > 256 {
        return;
    }
    let chave = (site.clone(), usuario.clone(), senha.clone());
    if *ULTIMA.get() == chave {
        return;
    }
    *ULTIMA.get() = chave;
    if todas().iter().any(|s| s.site == site && s.usuario == usuario && s.senha == senha) || dados::senha_nunca(&site) {
        return;
    }
    crate::web::postar(crate::web::Ev::SalvarSenha(site, usuario, senha));
}

/// a pergunta do Safari: "Salvar a senha?" (ou "Atualizar?"), com Nunca para este site
pub fn perguntar_salvar(site: &str, usuario: &str, senha: &str) {
    let existe = todas().iter().any(|s| s.site == site && s.usuario == usuario);
    let quem = if usuario.is_empty() { site.to_string() } else { format!("{usuario} — {site}") };
    let q = format!("{}\n\n{quem}\n\n{}", if existe { t("Update the saved password?") } else { t("Would you like to save this password?") }, t("Choose Cancel to never save passwords for this website."));
    match message_box(&q, "Safari", MB_YESNOCANCEL | MB_ICONQUESTION) {
        IDYES => guardar(site, usuario, senha),
        IDCANCEL => dados::marcar_senha_nunca(site),
        _ => {}
    }
}

/// página carregada: preenche usuário e senha guardados para o site (o de uso mais recente)
pub fn preencher(wv: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2, url: &str) {
    if a().privado || !a().ajustes.autofill_senhas || !url.starts_with("http") {
        return;
    }
    let site = dados::dominio(url);
    let Some(s) = todas().into_iter().filter(|s| s.site == site).max_by_key(|s| s.mudado) else { return };
    let d = json!({ "u": s.usuario, "p": s.senha }).to_string();
    let js = format!(
        r#"(d=>{{const vis=x=>x.offsetParent!==null;const p=[...document.querySelectorAll('input[type=password]')].find(x=>!x.value&&vis(x));if(!p)return;
const set=(el,v)=>{{const s=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set;s.call(el,v);el.dispatchEvent(new Event('input',{{bubbles:true}}));el.dispatchEvent(new Event('change',{{bubbles:true}}))}};
const ins=[...document.querySelectorAll('input')];for(let k=ins.indexOf(p)-1;k>=0;k--){{const x=ins[k];if(/^(text|email|tel|)$/.test(x.type)&&vis(x)){{if(!x.value&&d.u)set(x,d.u);break}}}}
set(p,d.p)}})({d})"#
    );
    crate::web::script(wv, &js, |_| {});
}

// ------------------------------------------------------------------ CSV (Chrome, Edge, Firefox)
/// uma linha de CSV com aspas ("a,b" e "" dentro)
fn campos_csv(linha: &str) -> Vec<String> {
    let mut v = Vec::new();
    let mut cur = String::new();
    let mut aspas = false;
    let mut it = linha.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if aspas && it.peek() == Some(&'"') => {
                cur.push('"');
                it.next();
            }
            '"' => aspas = !aspas,
            ',' if !aspas => v.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    v.push(cur);
    v
}
/// junta as linhas (um campo entre aspas pode ter quebra de linha)
fn linhas_csv(s: &str) -> Vec<String> {
    let mut v = Vec::new();
    let mut cur = String::new();
    let mut aspas = false;
    for c in s.chars() {
        if c == '"' {
            aspas = !aspas;
        }
        if (c == '\n' || c == '\r') && !aspas {
            if !cur.trim().is_empty() {
                v.push(std::mem::take(&mut cur));
            }
            cur.clear();
            continue;
        }
        cur.push(c);
    }
    if !cur.trim().is_empty() {
        v.push(cur);
    }
    v
}
/// importa um CSV; devolve quantas senhas entraram (as iguais não repetem; as mudadas atualizam)
pub fn importar_csv(caminho: &str) -> usize {
    let Ok(b) = std::fs::read(caminho) else { return 0 };
    let s = String::from_utf8_lossy(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b)).into_owned();
    let linhas = linhas_csv(&s);
    let Some(cab) = linhas.first() else { return 0 };
    let cab: Vec<String> = campos_csv(cab).iter().map(|x| x.trim().to_lowercase()).collect();
    let col = |nomes: &[&str]| cab.iter().position(|c| nomes.contains(&c.as_str()));
    let (Some(cu), Some(cs)) = (col(&["url", "origin", "website", "login_uri"]), col(&["password", "login_password"])) else { return 0 };
    let cn = col(&["username", "login_username", "user"]);
    let mut v = todas();
    let mut n = 0;
    let agora = dados::agora();
    for l in linhas.iter().skip(1) {
        let f = campos_csv(l);
        let url = f.get(cu).cloned().unwrap_or_default();
        let senha = f.get(cs).cloned().unwrap_or_default();
        let usuario = cn.and_then(|k| f.get(k).cloned()).unwrap_or_default();
        let site = dados::dominio(&url);
        if site.is_empty() || senha.is_empty() {
            continue;
        }
        if let Some(x) = v.iter_mut().find(|x| x.site == site && x.usuario == usuario) {
            if x.senha != senha {
                x.senha = senha;
                x.mudado = agora;
                n += 1;
            }
        } else {
            v.push(Senha { id: novo_id(), site, usuario, senha, mudado: agora });
            n += 1;
        }
    }
    if n > 0 {
        gravar(&v);
    }
    n
}

// ------------------------------------------------------------------ desbloquear para ver
/// até quando a lista fica aberta depois do Windows Hello (tick em ms; 5 minutos)
static ABERTA_ATE: Global<u32> = Global::new(0);
/// as senhas que o usuário mandou mostrar (ids)
static MOSTRANDO: Global<Vec<String>> = Global::new(Vec::new());

pub fn aberta() -> bool {
    let ate = *ABERTA_ATE.get();
    ate != 0 && crate::tick().wrapping_sub(ate) > u32::MAX / 2
}
pub fn trancar() {
    *ABERTA_ATE.get() = 0;
    MOSTRANDO.get().clear();
}
fn abrir_por_5_min() {
    *ABERTA_ATE.get() = crate::tick().wrapping_add(5 * 60 * 1000).max(1);
}
pub fn mostrando(id: &str) -> bool {
    MOSTRANDO.get().iter().any(|x| x == id)
}

/// o Windows Hello está configurado (rosto, digital ou PIN)?
fn hello_disponivel() -> bool {
    UserConsentVerifier::CheckAvailabilityAsync().and_then(|op| op.get()).is_ok_and(|v| v == UserConsentVerifierAvailability::Available)
}
/// Ajustes > Senhas > Desbloquear: o Windows Hello numa thread (a janela do Windows é de outro processo); a resposta
/// volta por Ev::Desbloqueio. Sem o Hello, a senha da conta do Windows num campo mascarado
pub fn desbloquear(r: RectF) {
    let h = a().hwnd.0 as isize;
    std::thread::spawn(move || {
        let resposta = (|| -> Result<Option<bool>> {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if !hello_disponivel() {
                return Ok(None);
            }
            let interop = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
            let op: IAsyncOperation<UserConsentVerificationResult> = unsafe { interop.RequestVerificationForWindowAsync(HWND(h as *mut _), &HSTRING::from(t("Safari wants to show your saved passwords.")))? };
            Ok(Some(op.get()? == UserConsentVerificationResult::Verified))
        })()
        .unwrap_or(Some(false));
        crate::web::postar_em(HWND(h as *mut _), crate::web::Ev::Desbloqueio(resposta, r.left, r.top, r.right, r.bottom));
    });
}
/// a resposta do Windows Hello (None: sem Hello, pede a senha da conta)
pub fn resposta_desbloqueio(ok: Option<bool>, r: RectF) {
    match ok {
        Some(true) => {
            abrir_por_5_min();
            crate::invalidar();
        }
        Some(false) => {}
        None => pedir_senha_da_conta(r),
    }
}
fn pedir_senha_da_conta(r: RectF) {
    app2d::field_open(r, "", 13.0, false, |texto, tecla| {
        if tecla == 0x0D && !texto.is_empty() {
            if confere_senha_da_conta(&texto) {
                abrir_por_5_min();
            } else {
                message_box(&t("The password is incorrect."), "Safari", MB_OK | MB_ICONWARNING);
            }
            crate::invalidar();
        }
    });
    // o campo mostra bolinhas no lugar das letras
    let fh = app2d::s().field.h;
    if !fh.0.is_null() {
        unsafe {
            let _ = SendMessageW(fh, 0x00CC /* EM_SETPASSWORDCHAR */, WPARAM(0x25CF), LPARAM(0));
        }
    }
}
/// confere a senha da conta atual do Windows (conta Microsoft: "MicrosoftAccount\e-mail", como a tela de bloqueio)
fn confere_senha_da_conta(senha: &str) -> bool {
    use comum::windows::Win32::NetworkManagement::NetManagement::*;
    unsafe {
        let mut u = [0u16; 256];
        let mut n = u.len() as u32;
        if GetUserNameW(PWSTR(u.as_mut_ptr()), &mut n).is_err() {
            return false;
        }
        let usuario = String::from_utf16_lossy(&u[..(n as usize).saturating_sub(1)]);
        let mut msa = String::new();
        let mut p24: *mut u8 = std::ptr::null_mut();
        if NetUserGetInfo(None, PCWSTR(u.as_ptr()), 24, &mut p24) == NERR_Success && !p24.is_null() {
            let ui24 = &*(p24 as *const USER_INFO_24);
            if ui24.usri24_internet_identity.as_bool() && !ui24.usri24_internet_principal_name.is_null() {
                msa = ui24.usri24_internet_principal_name.to_string().unwrap_or_default();
            }
            NetApiBufferFree(Some(p24 as *const _));
        }
        let (quem, dominio) = if msa.is_empty() { (usuario, Some(".".to_string())) } else { (format!("MicrosoftAccount\\{msa}"), None) };
        let mut pw: Vec<u16> = senha.encode_utf16().collect();
        pw.push(0);
        let dw = dominio.map(|d| wz(&d));
        let mut tok = HANDLE::default();
        let r = LogonUserW(pc(&wz(&quem)), dw.as_ref().map(|d| pc(d)).unwrap_or(PCWSTR::null()), PCWSTR(pw.as_ptr()), LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, &mut tok);
        for c in pw.iter_mut() {
            std::ptr::write_volatile(c, 0);
        }
        if !tok.is_invalid() {
            let _ = CloseHandle(tok);
        }
        r.is_ok()
    }
}

// ------------------------------------------------------------------ Ajustes > Senhas
/// os botões da lista: 10000+i copiar, 12000+i mostrar/esconder, 14000+i editar, 16000+i apagar
pub const MAX_LISTA: usize = 1500;
pub fn acao_ajustes(k: u16, r: RectF) {
    if !aberta() {
        return;
    }
    let mut v = todas();
    v.sort_by(|x, y| x.site.cmp(&y.site).then(x.usuario.cmp(&y.usuario)));
    let i = (k % 2000) as usize;
    let Some(s) = v.get(i).cloned() else { return };
    abrir_por_5_min();
    match k {
        10000..=11999 => {
            let _ = clipboard_set_text(a().hwnd, &s.senha);
        }
        12000..=13999 => {
            let m = MOSTRANDO.get();
            if let Some(p) = m.iter().position(|x| *x == s.id) {
                m.remove(p);
            } else {
                m.push(s.id.clone());
            }
        }
        14000..=15999 => {
            let id = s.id.clone();
            app2d::field_open(r, &s.senha, 13.0, false, move |texto, tecla| {
                if tecla == 0x0D && !texto.is_empty() {
                    let mut v = todas();
                    if let Some(x) = v.iter_mut().find(|x| x.id == id) {
                        x.senha = texto;
                        x.mudado = dados::agora();
                    }
                    gravar(&v);
                    crate::invalidar();
                }
            });
        }
        16000..=17999 => {
            let q = format!("{} “{}” — {}?", t("Delete the password for"), if s.usuario.is_empty() { "—" } else { &s.usuario }, s.site);
            if message_box(&q, "Safari", MB_OKCANCEL | MB_ICONQUESTION) == IDOK {
                let mut v = todas();
                v.retain(|x| x.id != s.id);
                gravar(&v);
                // a sincronização não traz de volta o que foi apagado aqui
                dados::anotar_senha_apagada(&s.id);
            }
        }
        _ => {}
    }
    crate::invalidar();
}
/// a lista da página Senhas (já ordenada como os botões esperam)
pub fn lista_ordenada() -> Vec<Senha> {
    let mut v = todas();
    v.sort_by(|x, y| x.site.cmp(&y.site).then(x.usuario.cmp(&y.usuario)));
    v.truncate(MAX_LISTA);
    v
}
/// Ajustes > Senhas > Importar: escolhe o CSV
pub fn escolher_csv() {
    if let Some(f) = pick_file(false, &[("CSV", "*.csv")], Some("csv"), None) {
        let n = importar_csv(&f);
        message_box(&format!("{} {n}", t("Passwords imported:")), "Safari", MB_OK | MB_ICONINFORMATION);
        crate::invalidar();
    }
}
