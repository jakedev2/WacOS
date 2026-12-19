//! Senhas (o app Passwords do macOS Sequoia): as contas guardadas, os códigos de verificação, as chaves-senha
//! (passkeys) do Windows Hello, as redes Wi-Fi do PC, os avisos de segurança e as apagadas recentemente.
//!
//! - As senhas são as mesmas do Safari: o cofre `%APPDATA%\Shell\Safari\senhas.dat` (JSON cifrado com o DPAPI, só a
//!   conta atual do Windows abre). O que o Safari não guarda (nome, notas, o segredo do código de verificação e as
//!   apagadas, por 30 dias) fica em `%APPDATA%\Shell\senhas-extra.dat`, cifrado do mesmo jeito.
//! - Cada mudança relê o cofre do disco e aplica só aquela mudança (o Safari pode ter guardado outra no meio tempo).
//! - Abre trancado: o Windows Hello (rosto, digital ou PIN) ou a senha da conta do Windows. Tranca de novo depois de
//!   5 minutos sem uso ou ao minimizar.
//! - Códigos de verificação: TOTP (RFC 6238, HMAC-SHA1, 6 dígitos, 30 s), com a chave ou o link otpauth://.
//! - Chaves-senha: a lista do Windows Hello (webauthn.dll), só para ver; apagar fica nas Configurações do Windows.
//! - Wi-Fi: os perfis do WLAN; a senha aparece quando o Windows deixa (as de rede pessoal; as outras pedem admin).
//!
//! No Leopard o app vira o Acesso às Chaves (Keychain Access) do 10.5: chaveiros e categorias à esquerda, a tabela
//! Nome/Tipo/Modificado/Chaveiro e a faixa de detalhes no alto.
#![windows_subsystem = "windows"]

use std::path::PathBuf;

use comum::app2d::{self, *};
use comum::ctxmenu::{self, Item};
use comum::windows::core::*;
use comum::windows::Foundation::IAsyncOperation;
use comum::windows::Security::Credentials::UI::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::NetworkManagement::WiFi::*;
use comum::windows::Win32::Security::Cryptography::*;
use comum::windows::Win32::Security::*;
use comum::windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use comum::windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use comum::windows::Win32::System::WinRT::IUserConsentVerifierInterop;
use comum::windows::Win32::System::WindowsProgramming::GetUserNameW;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;
use serde_json::{json, Value};

const BARRA: f32 = 52.0;
const SB: f32 = 240.0;
const LISTA: f32 = 290.0;
const ROW: f32 = 52.0;
const T_TICK: usize = 1;
const WM_DESTRAVOU: u32 = WM_APP + 6;
const TRANCA_SEG: u64 = 5 * 60;
const DIAS_APAGADA: i64 = 30;

// ================================================================== cofre
fn dpapi_cifrar(b: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let entrada = CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 };
        let mut saida = CRYPT_INTEGER_BLOB::default();
        CryptProtectData(&entrada, w!("Safari"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut saida).ok()?;
        let v = std::slice::from_raw_parts(saida.pbData, saida.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(saida.pbData as *mut _));
        Some(v)
    }
}
fn dpapi_abrir(b: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let entrada = CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 };
        let mut saida = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(&entrada, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut saida).ok()?;
        let v = std::slice::from_raw_parts(saida.pbData, saida.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(saida.pbData as *mut _));
        Some(v)
    }
}
fn ler_json(p: &PathBuf) -> Value {
    std::fs::read(p).ok().and_then(|b| dpapi_abrir(&b)).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null)
}
fn gravar_json(p: &PathBuf, v: &Value) -> bool {
    let Some(c) = dpapi_cifrar(v.to_string().as_bytes()) else { return false };
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, c).is_ok() && std::fs::rename(&tmp, p).is_ok()
}
fn cofre_safari() -> PathBuf {
    let d = data_path("Safari");
    let _ = std::fs::create_dir_all(&d);
    d.join("senhas.dat")
}
fn cofre_extra() -> PathBuf {
    data_path("senhas-extra.dat")
}
fn agora() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}
fn aleatorio(n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    unsafe {
        let _ = BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG);
    }
    b
}
fn novo_id() -> String {
    aleatorio(12).iter().map(|x| format!("{x:02x}")).collect()
}
/// a senha forte que o Mac sugere: três grupos de seis, com um número e uma maiúscula
fn senha_forte() -> String {
    const L: &[u8] = b"abcdefghijkmnopqrstuvwxyz";
    let r = aleatorio(24);
    let mut s: Vec<char> = (0..18).map(|i| L[r[i] as usize % L.len()] as char).collect();
    let up = r[18] as usize % 18;
    s[up] = s[up].to_ascii_uppercase();
    let mut dig = r[19] as usize % 18;
    if dig == up {
        dig = (dig + 1) % 18;
    }
    s[dig] = (b'0' + r[20] % 10) as char;
    format!("{}-{}-{}", s[0..6].iter().collect::<String>(), s[6..12].iter().collect::<String>(), s[12..18].iter().collect::<String>())
}

#[derive(Clone, Default, Debug)]
struct Conta {
    id: String,
    titulo: String,
    site: String,
    usuario: String,
    senha: String,
    notas: String,
    totp: String,
    mudado: i64,
    apagado: i64,
}
impl Conta {
    fn nome(&self) -> String {
        if !self.titulo.is_empty() {
            self.titulo.clone()
        } else if !self.site.is_empty() {
            self.site.clone()
        } else {
            tr_pick("Sem título", "Untitled")
        }
    }
}

fn txt(x: &Value, k: &str) -> String {
    x.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string()
}
/// lê os dois arquivos e junta: as do Safari com o que só este app guarda, e as apagadas
fn carregar() -> Vec<Conta> {
    let s = ler_json(&cofre_safari());
    let e = ler_json(&cofre_extra());
    let extra = e.get("contas").cloned().unwrap_or(Value::Null);
    let mut v: Vec<Conta> = Vec::new();
    for x in s.as_array().cloned().unwrap_or_default() {
        let id = txt(&x, "id");
        let ex = extra.get(&id).cloned().unwrap_or(Value::Null);
        v.push(Conta {
            titulo: txt(&ex, "titulo"),
            notas: txt(&ex, "notas"),
            totp: txt(&ex, "totp"),
            site: txt(&x, "site"),
            usuario: txt(&x, "usuario"),
            senha: txt(&x, "senha"),
            mudado: x.get("mudado").and_then(|v| v.as_i64()).unwrap_or(0),
            apagado: 0,
            id,
        });
    }
    let limite = agora() - DIAS_APAGADA * 86400;
    for x in e.get("apagadas").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
        let ap = x.get("apagado").and_then(|v| v.as_i64()).unwrap_or(0);
        if ap < limite || v.iter().any(|c| c.id == txt(&x, "id")) {
            continue;
        }
        v.push(Conta {
            id: txt(&x, "id"),
            titulo: txt(&x, "titulo"),
            site: txt(&x, "site"),
            usuario: txt(&x, "usuario"),
            senha: txt(&x, "senha"),
            notas: txt(&x, "notas"),
            totp: txt(&x, "totp"),
            mudado: x.get("mudado").and_then(|v| v.as_i64()).unwrap_or(0),
            apagado: ap,
        });
    }
    v.sort_by_key(|c| c.nome().to_lowercase());
    v
}
fn json_conta(c: &Conta) -> Value {
    json!({"id": c.id, "titulo": c.titulo, "site": c.site, "usuario": c.usuario, "senha": c.senha, "notas": c.notas, "totp": c.totp, "mudado": c.mudado, "apagado": c.apagado})
}
/// grava uma conta: relê o cofre do Safari, troca (ou põe) só esta e grava; o resto no arquivo extra
fn salvar(c: &Conta) -> bool {
    let mut s = ler_json(&cofre_safari()).as_array().cloned().unwrap_or_default();
    // o Safari descarta as sem site: o nome vale de site quando o site está vazio
    let site = if c.site.trim().is_empty() { c.nome() } else { c.site.trim().to_string() };
    let novo = json!({"id": c.id, "site": site, "usuario": c.usuario, "senha": c.senha, "mudado": c.mudado});
    if let Some(x) = s.iter_mut().find(|x| txt(x, "id") == c.id) {
        *x = novo;
    } else {
        s.push(novo);
    }
    if !gravar_json(&cofre_safari(), &Value::Array(s)) {
        return false;
    }
    let mut e = ler_json(&cofre_extra());
    if !e.is_object() {
        e = json!({});
    }
    if e.get("contas").map(|x| !x.is_object()).unwrap_or(true) {
        e["contas"] = json!({});
    }
    e["contas"][&c.id] = json!({"titulo": c.titulo, "notas": c.notas, "totp": c.totp});
    if let Some(ap) = e.get_mut("apagadas").and_then(|x| x.as_array_mut()) {
        ap.retain(|x| txt(x, "id") != c.id);
    }
    gravar_json(&cofre_extra(), &e)
}
/// apaga: sai do cofre do Safari e fica nas Apagadas por 30 dias
fn apagar(c: &Conta) {
    let mut s = ler_json(&cofre_safari()).as_array().cloned().unwrap_or_default();
    s.retain(|x| txt(x, "id") != c.id);
    let _ = gravar_json(&cofre_safari(), &Value::Array(s));
    // a sincronização do Safari não traz de volta o que foi apagado aqui
    let p = data_path("Safari").join("senhas_apagadas.txt");
    let mut l = read_lines(&p);
    if !l.iter().any(|x| x == &c.id) {
        l.push(c.id.clone());
        let _ = write_lines(&p, &l);
    }
    let mut e = ler_json(&cofre_extra());
    if !e.is_object() {
        e = json!({});
    }
    let mut copia = c.clone();
    copia.apagado = agora();
    let mut ap = e.get("apagadas").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    ap.retain(|x| txt(x, "id") != c.id);
    ap.push(json_conta(&copia));
    e["apagadas"] = Value::Array(ap);
    let _ = gravar_json(&cofre_extra(), &e);
}
fn apagar_de_vez(c: &Conta) {
    let mut e = ler_json(&cofre_extra());
    if let Some(ap) = e.get_mut("apagadas").and_then(|x| x.as_array_mut()) {
        ap.retain(|x| txt(x, "id") != c.id);
    }
    if let Some(m) = e.get_mut("contas").and_then(|x| x.as_object_mut()) {
        m.remove(&c.id);
    }
    let _ = gravar_json(&cofre_extra(), &e);
}
fn restaurar(c: &Conta) {
    let mut c = c.clone();
    c.apagado = 0;
    let _ = salvar(&c);
    // o id voltou: a sincronização pode trazê-lo de novo
    let p = data_path("Safari").join("senhas_apagadas.txt");
    let l: Vec<String> = read_lines(&p).into_iter().filter(|x| x != &c.id).collect();
    let _ = write_lines(&p, &l);
}

// ================================================================== TOTP (RFC 6238)
fn sha1(msg: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut m = msg.to_vec();
    let bits = (msg.len() as u64) * 8;
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend_from_slice(&bits.to_be_bytes());
    for bloco in m.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([bloco[i * 4], bloco[i * 4 + 1], bloco[i * 4 + 2], bloco[i * 4 + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut o = [0u8; 20];
    for i in 0..5 {
        o[i * 4..i * 4 + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    o
}
fn hmac_sha1(chave: &[u8], msg: &[u8]) -> [u8; 20] {
    let mut k = if chave.len() > 64 { sha1(chave).to_vec() } else { chave.to_vec() };
    k.resize(64, 0);
    let mut i: Vec<u8> = k.iter().map(|x| x ^ 0x36).collect();
    i.extend_from_slice(msg);
    let ih = sha1(&i);
    let mut o: Vec<u8> = k.iter().map(|x| x ^ 0x5c).collect();
    o.extend_from_slice(&ih);
    sha1(&o)
}
fn base32(s: &str) -> Option<Vec<u8>> {
    let mut bits = 0u64;
    let mut n = 0;
    let mut o = Vec::new();
    for c in s.chars().filter(|c| !c.is_whitespace() && *c != '-' && *c != '=') {
        let v = match c.to_ascii_uppercase() {
            x @ 'A'..='Z' => x as u64 - 'A' as u64,
            x @ '2'..='7' => x as u64 - '2' as u64 + 26,
            _ => return None,
        };
        bits = (bits << 5) | v;
        n += 5;
        if n >= 8 {
            n -= 8;
            o.push((bits >> n) as u8);
            bits &= (1 << n) - 1;
        }
    }
    if o.is_empty() { None } else { Some(o) }
}
/// a chave guardada: base32 puro ou o link otpauth://totp/...?secret=...
fn segredo(t: &str) -> Option<Vec<u8>> {
    let t = t.trim();
    if t.to_lowercase().starts_with("otpauth://") {
        let q = t.split('?').nth(1)?;
        let s = q.split('&').find_map(|p| p.strip_prefix("secret=").or_else(|| p.strip_prefix("SECRET=")))?;
        return base32(&s.replace("%20", ""));
    }
    base32(t)
}
fn codigo(t: &str, quando: u64) -> Option<String> {
    let k = segredo(t)?;
    let h = hmac_sha1(&k, &(quando / 30).to_be_bytes());
    let o = (h[19] & 0x0f) as usize;
    let v = (u32::from_be_bytes([h[o], h[o + 1], h[o + 2], h[o + 3]]) & 0x7fff_ffff) % 1_000_000;
    Some(format!("{:03} {:03}", v / 1000, v % 1000))
}
fn segundos() -> u64 {
    agora() as u64
}

// ================================================================== segurança
const COMUNS: &[&str] = &["123456", "password", "12345678", "qwerty", "123456789", "12345", "1234", "111111", "1234567", "dragon", "123123", "baseball", "abc123", "football", "monkey", "letmein", "696969", "shadow", "master", "666666", "qwertyuiop", "123321", "mustang", "1234567890", "michael", "654321", "superman", "1qaz2wsx", "7777777", "121212", "000000", "qazwsx", "123qwe", "killer", "trustno1", "jordan", "jennifer", "zxcvbnm", "asdfgh", "hunter", "buster", "soccer", "harley", "batman", "andrew", "tigger", "sunshine", "iloveyou", "senha", "senha123", "admin", "welcome", "passw0rd", "password1"];
#[derive(PartialEq, Clone, Copy)]
enum Risco {
    Nenhum,
    Fraca,
    Repetida,
}
fn fraca(s: &str) -> bool {
    let l = s.to_lowercase();
    // uma palavra comum com números no fim ("hunter22", "senha2024") também é fácil
    let base = l.trim_end_matches(|c: char| c.is_ascii_digit() || "!@#$.".contains(c));
    if s.chars().count() < 8 || COMUNS.contains(&l.as_str()) || COMUNS.contains(&base) {
        return true;
    }
    let tipos = [s.chars().any(|c| c.is_ascii_lowercase()), s.chars().any(|c| c.is_ascii_uppercase()), s.chars().any(|c| c.is_ascii_digit()), s.chars().any(|c| !c.is_ascii_alphanumeric())].iter().filter(|x| **x).count();
    // só letras ou só números, curta: fácil de adivinhar
    (tipos < 2 && s.chars().count() < 12) || (tipos < 3 && s.chars().count() < 10)
}
fn risco(c: &Conta, todas: &[Conta]) -> Risco {
    if c.senha.is_empty() || c.apagado != 0 {
        return Risco::Nenhum;
    }
    if todas.iter().any(|x| x.id != c.id && x.apagado == 0 && x.senha == c.senha) {
        return Risco::Repetida;
    }
    if fraca(&c.senha) {
        return Risco::Fraca;
    }
    Risco::Nenhum
}

// ================================================================== chaves-senha (webauthn.dll)
#[derive(Clone)]
struct Passkey {
    site: String,
    nome_site: String,
    usuario: String,
    exibicao: String,
}
#[repr(C)]
struct RpInfo {
    ver: u32,
    id: PCWSTR,
    nome: PCWSTR,
    icone: PCWSTR,
}
#[repr(C)]
struct UserInfo {
    ver: u32,
    cb_id: u32,
    pb_id: *const u8,
    nome: PCWSTR,
    icone: PCWSTR,
    exibicao: PCWSTR,
}
#[repr(C)]
struct CredDetalhe {
    ver: u32,
    cb_id: u32,
    pb_id: *const u8,
    rp: *const RpInfo,
    user: *const UserInfo,
    removivel: BOOL,
}
#[repr(C)]
struct CredLista {
    n: u32,
    itens: *const *const CredDetalhe,
}
#[repr(C)]
struct Opcoes {
    ver: u32,
    rp: PCWSTR,
    privado: BOOL,
}
fn passkeys() -> Vec<Passkey> {
    let mut v = Vec::new();
    unsafe {
        let Ok(dll) = LoadLibraryW(w!("webauthn.dll")) else { return v };
        let (Some(lista), Some(liberar)) = (GetProcAddress(dll, s!("WebAuthNGetPlatformCredentialList")), GetProcAddress(dll, s!("WebAuthNFreePlatformCredentialList"))) else { return v };
        let lista: extern "system" fn(*const Opcoes, *mut *mut CredLista) -> HRESULT = std::mem::transmute(lista);
        let liberar: extern "system" fn(*mut CredLista) = std::mem::transmute(liberar);
        let op = Opcoes { ver: 1, rp: PCWSTR::null(), privado: BOOL(0) };
        let mut l: *mut CredLista = std::ptr::null_mut();
        if lista(&op, &mut l).is_err() || l.is_null() {
            return v;
        }
        let lr = &*l;
        for i in 0..lr.n as usize {
            let d = *lr.itens.add(i);
            if d.is_null() {
                continue;
            }
            let d = &*d;
            let s = |p: PCWSTR| if p.is_null() { String::new() } else { p.to_string().unwrap_or_default() };
            let (site, nome_site) = if d.rp.is_null() { (String::new(), String::new()) } else { (s((*d.rp).id), s((*d.rp).nome)) };
            let (usuario, exibicao) = if d.user.is_null() { (String::new(), String::new()) } else { (s((*d.user).nome), s((*d.user).exibicao)) };
            v.push(Passkey { site, nome_site, usuario, exibicao });
        }
        liberar(l);
    }
    v.sort_by_key(|p| p.site.to_lowercase());
    v
}

// ================================================================== Wi-Fi (WLAN)
#[derive(Clone)]
struct Rede {
    ssid: String,
    senha: Option<String>,
    seguranca: String,
}
fn tag(xml: &str, nome: &str) -> String {
    let a = format!("<{nome}>");
    let b = format!("</{nome}>");
    xml.find(&a).and_then(|i| xml[i + a.len()..].find(&b).map(|j| xml[i + a.len()..i + a.len() + j].to_string())).unwrap_or_default()
}
fn redes() -> Vec<Rede> {
    let mut v: Vec<Rede> = Vec::new();
    unsafe {
        let (mut ver, mut h) = (0u32, HANDLE::default());
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return v;
        }
        let mut ifs: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut ifs) == 0 && !ifs.is_null() {
            let n = (*ifs).dwNumberOfItems as usize;
            let base = (*ifs).InterfaceInfo.as_ptr();
            for i in 0..n {
                let g = (*base.add(i)).InterfaceGuid;
                let mut pl: *mut WLAN_PROFILE_INFO_LIST = std::ptr::null_mut();
                if WlanGetProfileList(h, &g, None, &mut pl) != 0 || pl.is_null() {
                    continue;
                }
                let np = (*pl).dwNumberOfItems as usize;
                let pb = (*pl).ProfileInfo.as_ptr();
                for k in 0..np {
                    let nome = (*pb.add(k)).strProfileName;
                    let mut xml = PWSTR::null();
                    let mut fl = WLAN_PROFILE_GET_PLAINTEXT_KEY;
                    if WlanGetProfile(h, &g, PCWSTR(nome.as_ptr()), None, &mut xml, Some(&mut fl), None) == 0 && !xml.is_null() {
                        let x = xml.to_string().unwrap_or_default();
                        WlanFreeMemory(xml.0 as *const _);
                        let ssid = {
                            let s = tag(&tag(&x, "SSID"), "name");
                            if s.is_empty() { String::from_utf16_lossy(&nome[..nome.iter().position(|c| *c == 0).unwrap_or(0)]) } else { s }
                        };
                        if v.iter().any(|r| r.ssid == ssid) {
                            continue;
                        }
                        let protegida = tag(&x, "protected") == "true";
                        let chave = tag(&x, "keyMaterial");
                        let auth = tag(&x, "authentication");
                        let seguranca = match auth.as_str() {
                            "open" => tr_pick("Nenhuma", "None"),
                            "WPA2PSK" => "WPA2 Personal".into(),
                            "WPA3SAE" => "WPA3 Personal".into(),
                            "WPAPSK" => "WPA Personal".into(),
                            "WPA2" => "WPA2 Enterprise".into(),
                            "WPA3ENT" | "WPA3ENT192" => "WPA3 Enterprise".into(),
                            x => x.to_string(),
                        };
                        v.push(Rede { ssid, senha: if chave.is_empty() || protegida { None } else { Some(chave) }, seguranca });
                    }
                }
                WlanFreeMemory(pl as *const _);
            }
            WlanFreeMemory(ifs as *const _);
        }
        WlanCloseHandle(h, None);
    }
    v.sort_by_key(|r| r.ssid.to_lowercase());
    v
}

// ================================================================== estado
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cat {
    Todas,
    Passkeys,
    Codigos,
    Wifi,
    Seguranca,
    Apagadas,
}
const CATS: [Cat; 6] = [Cat::Todas, Cat::Passkeys, Cat::Codigos, Cat::Wifi, Cat::Seguranca, Cat::Apagadas];
fn cat_nome(c: Cat) -> String {
    match c {
        Cat::Todas => tr_pick("Todas", "All"),
        Cat::Passkeys => tr_pick("Chaves-senha", "Passkeys"),
        Cat::Codigos => tr_pick("Códigos", "Codes"),
        Cat::Wifi => "Wi-Fi".into(),
        Cat::Seguranca => tr_pick("Segurança", "Security"),
        Cat::Apagadas => tr_pick("Apagadas", "Deleted"),
    }
}
fn cat_cor(c: Cat) -> Cor {
    match c {
        Cat::Todas => rgb(0, 122, 255, 1.0),
        Cat::Passkeys => rgb(52, 199, 89, 1.0),
        Cat::Codigos => rgb(255, 204, 0, 1.0),
        Cat::Wifi => rgb(50, 173, 230, 1.0),
        Cat::Seguranca => rgb(255, 59, 48, 1.0),
        Cat::Apagadas => rgb(142, 142, 147, 1.0),
    }
}
fn cat_icone(c: Cat) -> &'static str {
    match c {
        Cat::Todas => "\u{E8D7}",     // chave
        Cat::Passkeys => "\u{E77B}",  // pessoa
        Cat::Codigos => "\u{E916}",   // relógio
        Cat::Wifi => "\u{E701}",      // wi-fi
        Cat::Seguranca => "\u{E7BA}", // aviso
        Cat::Apagadas => "\u{E74D}",  // lixo
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Sel {
    Nada,
    Conta(usize),
    Passkey(usize),
    Rede(usize),
}

#[derive(Clone, Copy)]
struct Hit {
    kind: i32,
    arg: i32,
    r: RectF,
}

struct St {
    contas: Vec<Conta>,
    pks: Option<Vec<Passkey>>,
    wifi: Option<Vec<Rede>>,
    cat: Cat,
    sel: Sel,
    busca: String,
    travado: bool,
    destravando: bool,
    ultimo_uso: u64,
    mostrar: bool, // a senha da conta escolhida está à mostra
    editando: bool,
    hits: Vec<Hit>,
    scroll: f32,
}
static A: Global<Option<St>> = Global::new(None);
fn a() -> &'static mut St {
    A.get().as_mut().unwrap()
}
fn leo() -> bool {
    comum::leopard::on()
}
fn hit(kind: i32, arg: i32, r: RectF) {
    a().hits.push(Hit { kind, arg, r });
}

fn recarregar() {
    let id = match a().sel {
        Sel::Conta(i) => a().contas.get(i).map(|c| c.id.clone()),
        _ => None,
    };
    a().contas = carregar();
    if let Some(id) = id {
        a().sel = a().contas.iter().position(|c| c.id == id).map(Sel::Conta).unwrap_or(Sel::Nada);
    }
}
fn itens() -> Vec<Sel> {
    let q = a().busca.to_lowercase();
    let bate = |t: &[&str]| q.is_empty() || t.iter().any(|x| x.to_lowercase().contains(&q));
    match a().cat {
        Cat::Passkeys => {
            let v = a().pks.get_or_insert_with(passkeys).clone();
            v.iter().enumerate().filter(|(_, p)| bate(&[&p.site, &p.usuario, &p.nome_site])).map(|(i, _)| Sel::Passkey(i)).collect()
        }
        Cat::Wifi => {
            let v = a().wifi.get_or_insert_with(redes).clone();
            v.iter().enumerate().filter(|(_, r)| bate(&[&r.ssid])).map(|(i, _)| Sel::Rede(i)).collect()
        }
        c => {
            let todas = a().contas.clone();
            todas
                .iter()
                .enumerate()
                .filter(|(_, x)| match c {
                    Cat::Apagadas => x.apagado != 0,
                    Cat::Codigos => x.apagado == 0 && !x.totp.is_empty(),
                    Cat::Seguranca => risco(x, &todas) != Risco::Nenhum,
                    _ => x.apagado == 0,
                })
                .filter(|(_, x)| bate(&[&x.nome(), &x.site, &x.usuario]))
                .map(|(i, _)| Sel::Conta(i))
                .collect()
        }
    }
}
fn contagem(c: Cat) -> usize {
    let todas = &a().contas;
    match c {
        Cat::Todas => todas.iter().filter(|x| x.apagado == 0).count(),
        Cat::Codigos => todas.iter().filter(|x| x.apagado == 0 && !x.totp.is_empty()).count(),
        Cat::Seguranca => todas.iter().filter(|x| risco(x, todas) != Risco::Nenhum).count(),
        Cat::Apagadas => todas.iter().filter(|x| x.apagado != 0).count(),
        Cat::Passkeys => a().pks.as_ref().map(|v| v.len()).unwrap_or(0),
        Cat::Wifi => a().wifi.as_ref().map(|v| v.len()).unwrap_or(0),
    }
}

// ================================================================== trancar / destrancar
fn hello_disponivel() -> bool {
    UserConsentVerifier::CheckAvailabilityAsync().and_then(|op| op.get()).is_ok_and(|v| v == UserConsentVerifierAvailability::Available)
}
fn destrancar() {
    if a().destravando {
        return;
    }
    a().destravando = true;
    invalidate();
    let h = wnd().0 as isize;
    std::thread::spawn(move || {
        let r = (|| -> Result<Option<bool>> {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if !hello_disponivel() {
                return Ok(None);
            }
            let interop = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
            let msg = HSTRING::from(tr_pick("O app Senhas quer mostrar suas senhas.", "Passwords wants to show your saved passwords."));
            let op: IAsyncOperation<UserConsentVerificationResult> = unsafe { interop.RequestVerificationForWindowAsync(HWND(h as *mut _), &msg)? };
            Ok(Some(op.get()? == UserConsentVerificationResult::Verified))
        })()
        .unwrap_or(Some(false));
        let w = match r {
            Some(true) => 1,
            Some(false) => 0,
            None => 2,
        };
        post(HWND(h as *mut _), WM_DESTRAVOU, w, 0);
    });
}
fn pedir_senha_da_conta() {
    let Some(ht) = a().hits.iter().find(|x| x.kind == 7).copied() else { return };
    let r = rf(ht.r.left, ht.r.top - 44.0, ht.r.right, ht.r.top - 14.0);
    field_open(r, "", 14.0, false, |t, tecla| {
        if tecla == VK_RETURN.0 as i32 && !t.is_empty() {
            if confere_senha_da_conta(&t) {
                a().travado = false;
                a().ultimo_uso = segundos();
            } else {
                message_box(&tr_pick("A senha está incorreta.", "The password is incorrect."), &tr_pick("Senhas", "Passwords"), MB_OK | MB_ICONWARNING);
            }
        }
        invalidate();
    });
    let fh = app2d::s().field.h;
    if !fh.0.is_null() {
        unsafe {
            let _ = SendMessageW(fh, 0x00CC /* EM_SETPASSWORDCHAR */, WPARAM(0x25CF), LPARAM(0));
        }
    }
}
/// a senha da conta atual do Windows (conta Microsoft: "MicrosoftAccount\e-mail", como a tela de bloqueio)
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
        let dw_ = dominio.map(|d| wz(&d));
        let mut tok = HANDLE::default();
        let r = LogonUserW(pc(&wz(&quem)), dw_.as_ref().map(|d| pc(d)).unwrap_or(PCWSTR::null()), PCWSTR(pw.as_ptr()), LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, &mut tok);
        for c in pw.iter_mut() {
            std::ptr::write_volatile(c, 0);
        }
        if !tok.is_invalid() {
            let _ = CloseHandle(tok);
        }
        r.is_ok()
    }
}
fn trancar() {
    if !app2d::s().field.h.0.is_null() {
        field_close();
    }
    a().travado = true;
    a().mostrar = false;
    a().editando = false;
    invalidate();
}

// ================================================================== desenho
fn cores() -> (Cor, Cor, Cor, Cor, Cor) {
    let d = dark() && !leo();
    let tinta = if d { rgb(245, 245, 247, 1.0) } else { rgb(29, 29, 31, 1.0) };
    let cinza = if d { rgb(152, 152, 157, 1.0) } else { rgb(110, 110, 115, 1.0) };
    let linha = if d { rgb(255, 255, 255, 0.10) } else { rgb(0, 0, 0, 0.10) };
    let fundo = if d { rgb(30, 30, 30, 1.0) } else { rgb(255, 255, 255, 1.0) };
    let cartao = if d { rgb(255, 255, 255, 0.06) } else { rgb(0, 0, 0, 0.035) };
    (tinta, cinza, linha, fundo, cartao)
}
fn destaque() -> Cor {
    if leo() { rgb(56, 117, 215, 1.0) } else { kit::destaque() }
}
fn cor_de(s: &str) -> Cor {
    const P: [(i32, i32, i32); 8] = [(0, 122, 255), (52, 199, 89), (255, 149, 0), (175, 82, 222), (255, 45, 85), (90, 200, 250), (88, 86, 214), (162, 132, 94)];
    let h = s.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    let c = P[h as usize % P.len()];
    rgb(c.0, c.1, c.2, 1.0)
}
/// o ícone da conta: o quadradinho com a inicial (o Mac mostra o ícone do site)
fn avatar(r: RectF, nome: &str, glifo: Option<&str>, cor: Cor) {
    fill(r, cor, (r.bottom - r.top) * 0.22);
    let s = (r.bottom - r.top) * 0.5;
    if let Some(g) = glifo {
        text(g, &fmt_full(s * 0.95, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false, Some(&icon_family())), r, rgb(255, 255, 255, 1.0));
    } else {
        let ini: String = nome.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into());
        text(&ini, &fmt_wa(s, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER), r, rgb(255, 255, 255, 1.0));
    }
}
fn data_txt(s: i64) -> String {
    if s <= 0 {
        return String::new();
    }
    let st = from_min(s / 60);
    format!("{} {}, {}", month_name(st.wMonth as i32), st.wDay, st.wYear)
}

fn tela_trancada(area: RectF) {
    let (tinta, cinza, _, _, _) = cores();
    let cx = (area.left + area.right) / 2.0;
    let cy = (area.top + area.bottom) / 2.0 - 40.0;
    avatar(rf(cx - 36.0, cy - 80.0, cx + 36.0, cy - 8.0), "", Some("\u{E8D7}"), rgb(0, 122, 255, 1.0));
    text(&tr_pick("O app Senhas está trancado", "Passwords Is Locked"), &fmt_wa(20.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER), rf(area.left, cy + 6.0, area.right, cy + 34.0), tinta);
    text(&tr_pick("Use o Windows Hello ou a senha da sua conta para destrancar.", "Use Windows Hello or your account password to unlock."), &fmt_wa(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER), rf(area.left, cy + 38.0, area.right, cy + 58.0), cinza);
    let r = rf(cx - 80.0, cy + 112.0, cx + 80.0, cy + 142.0);
    let rotulo = if a().destravando { tr_pick("Aguardando…", "Waiting…") } else { tr_pick("Destrancar", "Unlock") };
    kit::botao(kit::Botao::novo(r, &rotulo, kit::Papel::Principal));
    hit(7, 0, r);
}

fn barra_e_lateral() {
    let sz = size();
    let dark = dark();
    let vidro = bar() > 0.0;
    let (tinta, cinza, linha, _, _) = cores();
    fill(rf(0.0, 0.0, SB, sz.height), sidebar_color(), 0.0);
    fill(rf(SB - 0.5, 0.0, SB, sz.height), linha, 0.0);
    // a busca no alto da barra lateral, como no Senhas do Mac
    let sr = rf(12.0, BARRA + 4.0, SB - 12.0, BARRA + 32.0);
    glass_field(sr, dark);
    icon_search(pt(sr.left + 16.0, (sr.top + sr.bottom) / 2.0), cinza, 0.85);
    if app2d::s().field.h.0.is_null() || !BUSCANDO.load(std::sync::atomic::Ordering::Relaxed) {
        let f = fmt_wa(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
        let q = a().busca.clone();
        text(if q.is_empty() { "" } else { &q }, &f, rf(sr.left + 30.0, sr.top, sr.right - 8.0, sr.bottom), tinta);
        if q.is_empty() {
            text(&tr_pick("Buscar", "Search"), &f, rf(sr.left + 30.0, sr.top, sr.right - 8.0, sr.bottom), cinza);
        }
    }
    hit(4, 0, sr);
    // os seis quadros
    let tw = (SB - 24.0 - 8.0) / 2.0;
    let th = 60.0;
    let f_n = fmt_wa(20.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING);
    let f_r = fmt_wa(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING);
    for (i, c) in CATS.iter().enumerate() {
        let (col, lin) = (i % 2, i / 2);
        let r = rf(12.0 + col as f32 * (tw + 8.0), BARRA + 44.0 + lin as f32 * (th + 8.0), 12.0 + col as f32 * (tw + 8.0) + tw, BARRA + 44.0 + lin as f32 * (th + 8.0) + th);
        let sel = a().cat == *c;
        let fundo = if sel { cat_cor(*c) } else if dark { rgb(255, 255, 255, 0.08) } else { rgb(255, 255, 255, 1.0) };
        fill(r, fundo, 10.0);
        if !sel && !dark {
            stroke_rect(r, rgb(0, 0, 0, 0.06), 10.0, 0.75);
        }
        let ic = rf(r.left + 8.0, r.top + 8.0, r.left + 32.0, r.top + 32.0);
        circle(pt((ic.left + ic.right) / 2.0, (ic.top + ic.bottom) / 2.0), 12.0, if sel { rgb(255, 255, 255, 1.0) } else { cat_cor(*c) }, true, 1.0);
        text(cat_icone(*c), &fmt_full(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false, Some(&icon_family())), ic, if sel { cat_cor(*c) } else { rgb(255, 255, 255, 1.0) });
        let n = contagem(*c);
        let branco = rgb(255, 255, 255, 1.0);
        if !matches!(c, Cat::Passkeys | Cat::Wifi) || n > 0 {
            text(&n.to_string(), &f_n, rf(r.left, r.top + 6.0, r.right - 10.0, r.top + 32.0), if sel { branco } else { tinta });
        }
        text(&cat_nome(*c), &f_r, rf(r.left + 10.0, r.bottom - 24.0, r.right - 6.0, r.bottom - 6.0), if sel { branco } else { tinta });
        hit(1, i as i32, r);
    }
    // a barra de cima
    if !vidro {
        fill(rf(SB, 0.0, sz.width, BARRA), if dark { rgb(44, 44, 46, 1.0) } else { rgb(246, 246, 246, 1.0) }, 0.0);
        fill(rf(SB, BARRA - 0.5, sz.width, BARRA), linha, 0.0);
    }
    let f_t = fmt_wa(15.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING);
    text(&cat_nome(a().cat), &f_t, rf(SB + 16.0, 0.0, SB + 300.0, BARRA), tinta);
    let d = if vidro && comum::semaforo::direita() { 84.0 } else { 0.0 };
    let ic = fmt_full(15.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false, Some(&icon_family()));
    let mut x = sz.width - 14.0 - d;
    let mut bot = |kind: i32, glifo: &str| {
        let r = rf(x - 36.0, 8.0, x, 44.0);
        if vidro {
            glass_button(r, dark, false);
        }
        bar_button(r);
        text(glifo, &ic, r, tinta);
        hit(kind, 0, r);
        x -= 44.0;
    };
    if !a().travado {
        if matches!(a().sel, Sel::Conta(_)) {
            bot(5, if a().editando { "\u{E73E}" } else { "\u{E70F}" }); // concluído / editar
        }
        if !matches!(a().cat, Cat::Passkeys | Cat::Wifi) {
            bot(6, "\u{E710}"); // nova senha
        }
        bot(14, "\u{E72E}"); // trancar
    }
}

fn lista(area: RectF) {
    let (tinta, cinza, linha, _, _) = cores();
    let f1 = fmt_wa(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING);
    let f2 = fmt_wa(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    fill(rf(area.right - 0.5, area.top, area.right, area.bottom), linha, 0.0);
    let its = itens();
    push_clip(area);
    let mut y = area.top + 6.0 - a().scroll;
    let todas = a().contas.clone();
    for (k, s) in its.iter().enumerate() {
        let r = rf(area.left + 8.0, y, area.right - 8.0, y + ROW);
        y += ROW;
        if r.bottom < area.top || r.top > area.bottom {
            continue;
        }
        let sel = a().sel == *s;
        if sel {
            fill(r, destaque(), 8.0);
        }
        let (c1, c2) = if sel { (rgb(255, 255, 255, 1.0), rgb(255, 255, 255, 0.8)) } else { (tinta, cinza) };
        let av = rf(r.left + 8.0, r.top + 10.0, r.left + 40.0, r.top + 42.0);
        let (t1, t2) = match s {
            Sel::Conta(i) => {
                let c = &todas[*i];
                avatar(av, &c.nome(), None, cor_de(&c.nome()));
                let sub = if a().cat == Cat::Codigos { codigo(&c.totp, segundos()).unwrap_or_default() } else { c.usuario.clone() };
                // o ponto vermelho dos avisos, como na lista do Mac
                if risco(c, &todas) != Risco::Nenhum && a().cat != Cat::Seguranca {
                    circle(pt(r.right - 14.0, r.top + ROW / 2.0), 4.0, rgb(255, 59, 48, 1.0), true, 1.0);
                }
                (c.nome(), sub)
            }
            Sel::Passkey(i) => {
                let p = &a().pks.as_ref().unwrap()[*i];
                avatar(av, &p.site, None, cor_de(&p.site));
                (if p.nome_site.is_empty() { p.site.clone() } else { p.nome_site.clone() }, p.usuario.clone())
            }
            Sel::Rede(i) => {
                let rd = &a().wifi.as_ref().unwrap()[*i];
                avatar(av, "", Some("\u{E701}"), rgb(50, 173, 230, 1.0));
                (rd.ssid.clone(), rd.seguranca.clone())
            }
            Sel::Nada => (String::new(), String::new()),
        };
        text(&t1, &f1, rf(av.right + 10.0, r.top + 8.0, r.right - 22.0, r.top + 26.0), c1);
        text(&t2, &f2, rf(av.right + 10.0, r.top + 27.0, r.right - 22.0, r.top + 44.0), c2);
        if !sel && k + 1 < its.len() {
            fill(rf(av.right + 10.0, r.bottom - 0.25, r.right, r.bottom + 0.25), linha, 0.0);
        }
        hit(2, k as i32, r);
    }
    pop_clip();
    if its.is_empty() {
        let f = fmt_wa(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
        let msg = match a().cat {
            Cat::Passkeys => tr_pick("Nenhuma chave-senha neste PC", "No passkeys on this PC"),
            Cat::Wifi => tr_pick("Nenhuma rede Wi-Fi", "No Wi-Fi networks"),
            Cat::Seguranca => tr_pick("Nenhum problema encontrado", "No issues found"),
            Cat::Apagadas => tr_pick("Nada apagado", "No deleted items"),
            Cat::Codigos => tr_pick("Nenhum código", "No codes"),
            Cat::Todas => tr_pick("Nenhuma senha", "No passwords"),
        };
        text(&msg, &f, rf(area.left, area.top + 60.0, area.right, area.top + 90.0), cinza);
    }
}

/// uma linha do cartão de detalhes: rótulo à esquerda, valor à direita
fn linha_det(r: RectF, rotulo: &str, valor: &str, cor_valor: Cor, kind: i32, arg: i32) {
    let (_, cinza, _, _, _) = cores();
    let fr = fmt_wa(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    text(rotulo, &fr, rf(r.left + 14.0, r.top, r.left + 150.0, r.bottom), cinza);
    text(valor, &fr, rf(r.left + 150.0, r.top, r.right - 14.0, r.bottom), cor_valor);
    if kind > 0 {
        hit(kind, arg, rf(r.left + 140.0, r.top, r.right, r.bottom));
    }
}
fn detalhe(area: RectF) {
    let (tinta, cinza, linha, _, cartao) = cores();
    let x = area.left + 32.0;
    let xr = (area.right - 32.0).min(x + 620.0);
    let mut y = area.top + 26.0;
    let f_nome = fmt_wa(22.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING);
    let f_sub = fmt_wa(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    let rl = 44.0;
    match a().sel {
        Sel::Nada => {
            let f = fmt_wa(15.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
            text(&tr_pick("Nenhum Item Selecionado", "No Item Selected"), &f, rf(area.left, (area.top + area.bottom) / 2.0 - 15.0, area.right, (area.top + area.bottom) / 2.0 + 15.0), cinza);
        }
        Sel::Conta(i) => {
            let todas = a().contas.clone();
            let c = todas[i].clone();
            avatar(rf(x, y, x + 56.0, y + 56.0), &c.nome(), None, cor_de(&c.nome()));
            let nr = rf(x + 70.0, y + 4.0, xr, y + 34.0);
            text(&c.nome(), &f_nome, nr, tinta);
            if a().editando {
                hit(3, 0, nr);
            }
            let sub = if c.apagado != 0 {
                let resta = DIAS_APAGADA - (agora() - c.apagado) / 86400;
                tr_pick("Apagada — some em {} dias", "Deleted — removed in {} days").replace("{}", &resta.max(0).to_string())
            } else {
                format!("{} {}", tr_pick("Modificada em", "Last modified"), data_txt(c.mudado))
            };
            text(&sub, &f_sub, rf(x + 70.0, y + 34.0, xr, y + 52.0), cinza);
            y += 76.0;
            // o aviso de segurança no alto, como no Mac
            let rk = risco(&c, &todas);
            if rk != Risco::Nenhum {
                let (t1, t2) = match rk {
                    Risco::Repetida => (tr_pick("Senha Repetida", "Reused Password"), tr_pick("Esta senha também é usada em outras contas. Use uma senha diferente em cada site.", "This password is used on other accounts. Use a different password for each website.")),
                    _ => (tr_pick("Senha Fraca", "Weak Password"), tr_pick("Esta senha é fácil de adivinhar. Troque por uma senha forte.", "This password is easy to guess. Change it to a strong password.")),
                };
                let r = rf(x, y, xr, y + 64.0);
                fill(r, rgb(255, 59, 48, 0.12), 10.0);
                text("\u{E7BA}", &fmt_full(16.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false, Some(&icon_family())), rf(r.left + 8.0, r.top + 8.0, r.left + 36.0, r.top + 34.0), rgb(255, 59, 48, 1.0));
                text(&t1, &fmt_wa(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING), rf(r.left + 40.0, r.top + 8.0, r.right - 10.0, r.top + 28.0), tinta);
                let fw = fmt_full(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, true, None);
                unsafe {
                    let _ = fw.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                }
                text(&t2, &fw, rf(r.left + 40.0, r.top + 28.0, r.right - 10.0, r.bottom - 4.0), cinza);
                y += 76.0;
            }
            // o cartão
            let ed = a().editando;
            let mut linhas: Vec<(String, String, Cor, i32, i32)> = Vec::new();
            linhas.push((tr_pick("Usuário", "User Name"), if c.usuario.is_empty() && ed { tr_pick("adicionar", "add") } else { c.usuario.clone() }, tinta, if ed { 3 } else { 8 }, 1));
            let senha_v = if a().mostrar || ed { c.senha.clone() } else { "•".repeat(c.senha.chars().count().clamp(8, 16)) };
            linhas.push((tr_pick("Senha", "Password"), senha_v, tinta, if ed { 3 } else { 9 }, 2));
            if !c.totp.is_empty() {
                let cod = codigo(&c.totp, segundos()).unwrap_or_else(|| tr_pick("chave inválida", "invalid key"));
                linhas.push((tr_pick("Código de Verificação", "Verification Code"), cod, tinta, if ed { 3 } else { 8 }, 5));
            } else if c.apagado == 0 {
                linhas.push((tr_pick("Código de Verificação", "Verification Code"), tr_pick("Configurar Código…", "Set Up Verification Code…"), destaque(), 3, 5));
            }
            linhas.push((tr_pick("Sites", "Websites"), if c.site.is_empty() && ed { tr_pick("adicionar", "add") } else { c.site.clone() }, if ed { tinta } else { destaque() }, if ed { 3 } else { 12 }, 3));
            let h = linhas.len() as f32 * rl;
            fill(rf(x, y, xr, y + h), cartao, 10.0);
            for (k, (rot, val, cor, kind, arg)) in linhas.iter().enumerate() {
                let r = rf(x, y + k as f32 * rl, xr, y + (k + 1) as f32 * rl);
                if k > 0 {
                    fill(rf(r.left + 14.0, r.top, r.right, r.top + 0.5), linha, 0.0);
                }
                linha_det(r, rot, val, *cor, *kind, *arg);
                // o anel que conta os 30 s do código
                if *arg == 5 && !c.totp.is_empty() && !ed {
                    let resta = 30 - (segundos() % 30);
                    let cc = pt(r.right - 26.0, (r.top + r.bottom) / 2.0);
                    circle(cc, 9.0, linha, false, 2.0);
                    let mut pts = Vec::new();
                    let fr = resta as f32 / 30.0;
                    for s in 0..=24 {
                        let ang = -std::f32::consts::FRAC_PI_2 + fr * std::f32::consts::TAU * s as f32 / 24.0;
                        pts.push(pt(cc.x + 9.0 * ang.cos(), cc.y + 9.0 * ang.sin()));
                    }
                    polyline(&pts, if resta <= 5 { rgb(255, 59, 48, 1.0) } else { destaque() }, 2.0, false);
                }
            }
            y += h + 16.0;
            // as notas
            let nr = rf(x, y, xr, y + 74.0);
            fill(nr, cartao, 10.0);
            text(&tr_pick("Notas", "Notes"), &f_sub, rf(nr.left + 14.0, nr.top + 8.0, nr.right, nr.top + 24.0), cinza);
            let fw = fmt_full(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, true, None);
            unsafe {
                let _ = fw.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            }
            let nt = if c.notas.is_empty() { tr_pick("Adicionar Notas", "Add Notes") } else { c.notas.clone() };
            text(&nt, &fw, rf(nr.left + 14.0, nr.top + 28.0, nr.right - 14.0, nr.bottom - 6.0), if c.notas.is_empty() { cinza } else { tinta });
            hit(3, 4, nr);
            y += 90.0;
            // apagar / recuperar
            if c.apagado != 0 {
                let r1 = rf(x, y, x + 140.0, y + 30.0);
                kit::botao(kit::Botao::novo(r1, &tr_pick("Recuperar", "Recover"), kit::Papel::Principal));
                hit(10, 0, r1);
                let r2 = rf(x + 150.0, y, x + 310.0, y + 30.0);
                kit::botao(kit::Botao::novo(r2, &tr_pick("Apagar Agora", "Delete Now"), kit::Papel::Perigo));
                hit(11, 0, r2);
            } else if ed {
                let r2 = rf(x, y, x + 160.0, y + 30.0);
                kit::botao(kit::Botao::novo(r2, &tr_pick("Apagar Senha", "Delete Password"), kit::Papel::Perigo));
                hit(11, 0, r2);
            }
        }
        Sel::Passkey(i) => {
            let p = a().pks.as_ref().unwrap()[i].clone();
            avatar(rf(x, y, x + 56.0, y + 56.0), &p.site, None, cor_de(&p.site));
            text(if p.nome_site.is_empty() { &p.site } else { &p.nome_site }, &f_nome, rf(x + 70.0, y + 4.0, xr, y + 34.0), tinta);
            text(&tr_pick("Chave-senha do Windows Hello", "Windows Hello passkey"), &f_sub, rf(x + 70.0, y + 34.0, xr, y + 52.0), cinza);
            y += 76.0;
            let ls = [(tr_pick("Usuário", "User Name"), p.usuario.clone()), (tr_pick("Nome", "Display Name"), p.exibicao.clone()), (tr_pick("Site", "Website"), p.site.clone()), (tr_pick("Chave-senha", "Passkey"), tr_pick("Guardada neste PC", "Stored on this PC"))];
            let ls: Vec<_> = ls.into_iter().filter(|(_, v)| !v.is_empty()).collect();
            let h = ls.len() as f32 * rl;
            fill(rf(x, y, xr, y + h), cartao, 10.0);
            for (k, (r_, v)) in ls.iter().enumerate() {
                let r = rf(x, y + k as f32 * rl, xr, y + (k + 1) as f32 * rl);
                if k > 0 {
                    fill(rf(r.left + 14.0, r.top, r.right, r.top + 0.5), linha, 0.0);
                }
                linha_det(r, r_, v, tinta, 0, 0);
            }
            y += h + 16.0;
            let r = rf(x, y, x + 260.0, y + 30.0);
            kit::botao(kit::Botao::novo(r, &tr_pick("Gerenciar nas Configurações…", "Manage in Settings…"), kit::Papel::Normal));
            hit(15, 0, r);
        }
        Sel::Rede(i) => {
            let rd = a().wifi.as_ref().unwrap()[i].clone();
            avatar(rf(x, y, x + 56.0, y + 56.0), "", Some("\u{E701}"), rgb(50, 173, 230, 1.0));
            text(&rd.ssid, &f_nome, rf(x + 70.0, y + 4.0, xr, y + 34.0), tinta);
            text(&tr_pick("Rede Wi-Fi", "Wi-Fi Network"), &f_sub, rf(x + 70.0, y + 34.0, xr, y + 52.0), cinza);
            y += 76.0;
            let senha = match &rd.senha {
                Some(s) if a().mostrar => s.clone(),
                Some(s) => "•".repeat(s.chars().count().clamp(8, 16)),
                None => tr_pick("Só um administrador pode ver", "Only an administrator can view"),
            };
            fill(rf(x, y, xr, y + 2.0 * rl), cartao, 10.0);
            linha_det(rf(x, y, xr, y + rl), &tr_pick("Senha", "Password"), &senha, if rd.senha.is_some() { tinta } else { cinza }, if rd.senha.is_some() { 9 } else { 0 }, 2);
            fill(rf(x + 14.0, y + rl, xr, y + rl + 0.5), linha, 0.0);
            linha_det(rf(x, y + rl, xr, y + 2.0 * rl), &tr_pick("Segurança", "Security"), &rd.seguranca, tinta, 0, 0);
        }
    }
}

// ---- Leopard: Acesso às Chaves
fn paint_leopard() {
    let sz = size();
    let preto = rgb(0, 0, 0, 1.0);
    let cinza = rgb(110, 110, 110, 1.0);
    unsafe { comum::leopard::metal(app2d::rt(), rf(0.0, 0.0, sz.width, BARRA), true, false, true, 0.0) };
    let ft = fmt_wa(11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
    text(&tr_pick("Acesso às Chaves", "Keychain Access"), &ft, rf(0.0, 0.0, sz.width, 14.0), rgb(40, 40, 40, 1.0));
    // o cadeado: clicar tranca (ou destranca) o chaveiro
    let cad = rf(14.0, 16.0, 44.0, 46.0);
    text(if a().travado { "\u{E72E}" } else { "\u{E785}" }, &fmt_full(20.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false, Some(&icon_family())), cad, rgb(60, 60, 60, 1.0));
    hit(if a().travado { 7 } else { 14 }, 0, cad);
    let fr = fmt_wa(11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    text(&if a().travado { tr_pick("Clique para destrancar o chaveiro “login”.", "Click to unlock the “login” keychain.") } else { tr_pick("Clique para trancar o chaveiro “login”.", "Click to lock the “login” keychain.") }, &fr, rf(50.0, 20.0, 360.0, 42.0), rgb(40, 40, 40, 1.0));
    let sr = rf(sz.width - 210.0, 17.0, sz.width - 14.0, 41.0);
    fill(sr, rgb(255, 255, 255, 1.0), 12.0);
    stroke_rect(sr, rgb(0, 0, 0, 0.45), 12.0, 1.0);
    icon_search(pt(sr.left + 14.0, 29.0), rgb(90, 90, 90, 1.0), 0.8);
    if app2d::s().field.h.0.is_null() {
        let q = a().busca.clone();
        text(if q.is_empty() { "" } else { &q }, &fr, rf(sr.left + 26.0, sr.top, sr.right - 8.0, sr.bottom), preto);
    }
    hit(4, 0, sr);
    fill(rf(0.0, BARRA - 1.0, sz.width, BARRA), rgb(0, 0, 0, 0.45), 0.0);
    // à esquerda: Chaveiros e Categoria
    let lw = 180.0;
    fill(rf(0.0, BARRA, lw, sz.height), comum::leopard::sidebar(true, false), 0.0);
    fill(rf(lw, BARRA, lw + 1.0, sz.height), rgb(0, 0, 0, 0.35), 0.0);
    let fh = fmt_wa(11.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING);
    let fi = fmt_wa(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    let mut y = BARRA + 8.0;
    text(&tr_pick("CHAVEIROS", "KEYCHAINS"), &fh, rf(10.0, y, lw, y + 16.0), rgb(110, 120, 135, 1.0));
    y += 20.0;
    for k in ["login", "System"] {
        text(k, &fi, rf(30.0, y, lw, y + 20.0), preto);
        y += 20.0;
    }
    y += 10.0;
    text(&tr_pick("CATEGORIA", "CATEGORY"), &fh, rf(10.0, y, lw, y + 16.0), rgb(110, 120, 135, 1.0));
    y += 20.0;
    let nomes_leo = |c: Cat| match c {
        Cat::Todas => tr_pick("Todos os Itens", "All Items"),
        Cat::Passkeys => tr_pick("Chaves", "Keys"),
        Cat::Codigos => tr_pick("Códigos", "Codes"),
        Cat::Wifi => tr_pick("Redes AirPort", "AirPort Networks"),
        Cat::Seguranca => tr_pick("Senhas Fracas", "Weak Passwords"),
        Cat::Apagadas => tr_pick("Apagados", "Deleted"),
    };
    for (i, c) in CATS.iter().enumerate() {
        let r = rf(0.0, y, lw, y + 20.0);
        let sel = a().cat == *c;
        if sel {
            unsafe {
                if let Some(lb) = linear(app2d::rt(), &[(0.0, rgb(96, 152, 226, 1.0)), (1.0, rgb(41, 102, 200, 1.0))], pt(0.0, r.top), pt(0.0, r.bottom)) {
                    app2d::rt().FillRectangle(&r, &lb);
                }
            }
        }
        text(&nomes_leo(*c), &fi, rf(30.0, r.top, lw, r.bottom), if sel { rgb(255, 255, 255, 1.0) } else { preto });
        hit(1, i as i32, r);
        y += 20.0;
    }
    let area = rf(lw + 1.0, BARRA, sz.width, sz.height);
    fill(area, rgb(255, 255, 255, 1.0), 0.0);
    if a().travado {
        let f = fmt_wa(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
        text(&tr_pick("O chaveiro “login” está trancado.", "The “login” keychain is locked."), &f, rf(area.left, area.top + 120.0, area.right, area.top + 150.0), cinza);
        let r = rf((area.left + area.right) / 2.0 - 70.0, area.top + 160.0, (area.left + area.right) / 2.0 + 70.0, area.top + 186.0);
        kit::botao(kit::Botao::novo(r, &tr_pick("Destrancar", "Unlock"), kit::Papel::Principal));
        hit(7, 0, r);
        return;
    }
    // a faixa de detalhes no alto
    let info = rf(area.left, area.top, area.right, area.top + 86.0);
    unsafe {
        if let Some(lb) = linear(app2d::rt(), &[(0.0, rgb(250, 250, 250, 1.0)), (1.0, rgb(232, 232, 232, 1.0))], pt(0.0, info.top), pt(0.0, info.bottom)) {
            app2d::rt().FillRectangle(&info, &lb);
        }
    }
    fill(rf(info.left, info.bottom - 1.0, info.right, info.bottom), rgb(0, 0, 0, 0.3), 0.0);
    let fb = fmt_wa(13.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING);
    let fs = fmt_wa(11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    let its = itens();
    let (nome, l2, l3) = match a().sel {
        Sel::Conta(i) => {
            let c = &a().contas[i];
            (c.nome(), format!("{}: {}", tr_pick("Tipo", "Kind"), tr_pick("senha de site", "Web form password")), format!("{}: {}   {}: {}", tr_pick("Conta", "Account"), c.usuario, tr_pick("Onde", "Where"), c.site))
        }
        Sel::Passkey(i) => {
            let p = &a().pks.as_ref().unwrap()[i];
            (p.site.clone(), format!("{}: {}", tr_pick("Tipo", "Kind"), tr_pick("chave pública", "public key")), format!("{}: {}", tr_pick("Conta", "Account"), p.usuario))
        }
        Sel::Rede(i) => {
            let r = &a().wifi.as_ref().unwrap()[i];
            (r.ssid.clone(), format!("{}: {}", tr_pick("Tipo", "Kind"), tr_pick("senha de rede AirPort", "AirPort network password")), r.seguranca.clone())
        }
        Sel::Nada => (String::new(), String::new(), format!("{} {}", its.len(), tr_pick("itens", "items"))),
    };
    text("\u{E8D7}", &fmt_full(34.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false, Some(&icon_family())), rf(info.left + 10.0, info.top + 14.0, info.left + 70.0, info.top + 74.0), rgb(200, 160, 40, 1.0));
    text(&nome, &fb, rf(info.left + 80.0, info.top + 12.0, info.right - 10.0, info.top + 30.0), preto);
    text(&l2, &fs, rf(info.left + 80.0, info.top + 32.0, info.right - 10.0, info.top + 48.0), cinza);
    text(&l3, &fs, rf(info.left + 80.0, info.top + 48.0, info.right - 10.0, info.top + 64.0), cinza);
    // a tabela
    let t0 = info.bottom;
    let cab = rf(area.left, t0, area.right, t0 + 18.0);
    unsafe {
        if let Some(lb) = linear(app2d::rt(), &[(0.0, rgb(255, 255, 255, 1.0)), (1.0, rgb(226, 226, 226, 1.0))], pt(0.0, cab.top), pt(0.0, cab.bottom)) {
            app2d::rt().FillRectangle(&cab, &lb);
        }
    }
    fill(rf(cab.left, cab.bottom - 1.0, cab.right, cab.bottom), rgb(0, 0, 0, 0.3), 0.0);
    let w = area.right - area.left;
    let cols = [(tr_pick("Nome", "Name"), 0.0), (tr_pick("Tipo", "Kind"), 0.40), (tr_pick("Modificado", "Date Modified"), 0.68), (tr_pick("Chaveiro", "Keychain"), 0.86)];
    for (n, f) in &cols {
        let cx = area.left + w * f;
        text(n, &fs, rf(cx + 6.0, cab.top, cx + w * 0.3, cab.bottom), preto);
        if *f > 0.0 {
            fill(rf(cx, cab.top + 2.0, cx + 1.0, cab.bottom - 2.0), rgb(0, 0, 0, 0.2), 0.0);
        }
    }
    push_clip(rf(area.left, cab.bottom, area.right, sz.height));
    let mut y = cab.bottom - a().scroll;
    for (k, s) in its.iter().enumerate() {
        let r = rf(area.left, y, area.right, y + 18.0);
        y += 18.0;
        if r.top > sz.height {
            break;
        }
        let sel = a().sel == *s;
        if sel {
            fill(r, rgb(56, 117, 215, 1.0), 0.0);
        } else if k % 2 == 1 {
            fill(r, rgb(237, 243, 254, 1.0), 0.0);
        }
        let cor = if sel { rgb(255, 255, 255, 1.0) } else { preto };
        let (n, t, d) = match s {
            Sel::Conta(i) => {
                let c = &a().contas[*i];
                (c.nome(), tr_pick("senha de site", "Web form password"), data_txt(c.mudado))
            }
            Sel::Passkey(i) => (a().pks.as_ref().unwrap()[*i].site.clone(), tr_pick("chave pública", "public key"), String::new()),
            Sel::Rede(i) => (a().wifi.as_ref().unwrap()[*i].ssid.clone(), tr_pick("senha de rede AirPort", "AirPort network password"), String::new()),
            Sel::Nada => Default::default(),
        };
        for (val, f) in [(n, 0.0), (t, 0.40), (d, 0.68), ("login".to_string(), 0.86)] {
            let cx = area.left + w * f;
            text(&val, &fs, rf(cx + 6.0, r.top, cx + w * if f == 0.0 { 0.39 } else { 0.27 }, r.bottom), cor);
        }
        hit(2, k as i32, r);
    }
    pop_clip();
}

fn paint() {
    if !begin_paint() {
        return;
    }
    a().hits.clear();
    if leo() {
        paint_leopard();
        end_paint();
        return;
    }
    let sz = size();
    let (_, _, _, fundo, _) = cores();
    clear(fundo);
    if a().travado {
        tela_trancada(rf(0.0, BARRA, sz.width, sz.height));
        let (tinta, _, _, _, _) = cores();
        text(&tr_pick("Senhas", "Passwords"), &fmt_wa(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER), rf(0.0, 0.0, sz.width, BARRA), tinta);
        end_paint();
        return;
    }
    let lw = LISTA.min((sz.width - SB) * 0.45);
    lista(rf(SB, BARRA, SB + lw, sz.height));
    push_clip(rf(SB + lw, BARRA, sz.width, sz.height));
    detalhe(rf(SB + lw, BARRA, sz.width, sz.height));
    pop_clip();
    barra_e_lateral();
    end_paint();
}

// ================================================================== ações
static BUSCANDO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn conta_sel() -> Option<Conta> {
    match a().sel {
        Sel::Conta(i) => a().contas.get(i).cloned(),
        _ => None,
    }
}
fn editar_campo(campo: i32) {
    let Some(c) = conta_sel() else { return };
    let x0 = SB + LISTA.min((size().width - SB) * 0.45) + 32.0;
    let xr = (size().width - 32.0).min(x0 + 620.0);
    let atual = match campo {
        0 => c.titulo.clone(),
        1 => c.usuario.clone(),
        2 => c.senha.clone(),
        3 => c.site.clone(),
        4 => c.notas.clone(),
        5 => c.totp.clone(),
        _ => return,
    };
    // o campo aparece em cima do valor (a linha que foi clicada)
    let ht = a().hits.iter().find(|h| h.kind == 3 && h.arg == campo).copied();
    let r = match (campo, ht) {
        (0, Some(h)) => rf(h.r.left, h.r.top, xr, h.r.bottom),
        (4, Some(h)) => rf(h.r.left + 14.0, h.r.top + 30.0, h.r.right - 14.0, h.r.top + 52.0),
        (_, Some(h)) => rf(h.r.left + 10.0, h.r.top + 8.0, h.r.right - 14.0, h.r.bottom - 8.0),
        _ => rf(x0, BARRA + 40.0, xr, BARRA + 70.0),
    };
    let id = c.id.clone();
    BUSCANDO.store(false, std::sync::atomic::Ordering::Relaxed);
    field_open(r, &atual, if campo == 0 { 20.0 } else { 13.0 }, campo == 0, move |t, tecla| {
        if tecla == VK_ESCAPE.0 as i32 {
            invalidate();
            return;
        }
        let Some(mut c) = a().contas.iter().find(|x| x.id == id).cloned() else { return };
        let t = t.trim().to_string();
        match campo {
            0 => c.titulo = t,
            1 => c.usuario = t,
            2 => {
                if t.is_empty() {
                    return;
                }
                c.senha = t
            }
            3 => c.site = t,
            4 => c.notas = t,
            5 => {
                if !t.is_empty() && segredo(&t).is_none() {
                    message_box(&tr_pick("A chave de configuração não é válida. Cole a chave (letras e números) ou o link otpauth:// que o site mostrou.", "The setup key isn’t valid. Paste the key (letters and numbers) or the otpauth:// link the website showed."), &tr_pick("Senhas", "Passwords"), MB_OK | MB_ICONWARNING);
                    return;
                }
                c.totp = t
            }
            _ => {}
        }
        c.mudado = agora();
        if !salvar(&c) {
            message_box(&tr_pick("Não foi possível guardar a mudança.", "The change couldn’t be saved."), &tr_pick("Senhas", "Passwords"), MB_OK | MB_ICONERROR);
        }
        recarregar();
        invalidate();
    });
}
fn nova() {
    let c = Conta { id: novo_id(), titulo: String::new(), site: String::new(), usuario: String::new(), senha: senha_forte(), mudado: agora(), ..Default::default() };
    let mut c2 = c.clone();
    c2.titulo = tr_pick("Nova Senha", "New Password");
    let _ = salvar(&c2);
    a().cat = Cat::Todas;
    a().busca.clear();
    recarregar();
    a().sel = a().contas.iter().position(|x| x.id == c.id).map(Sel::Conta).unwrap_or(Sel::Nada);
    a().editando = true;
    invalidate();
}
fn copiar(t: &str) {
    let _ = clipboard_set_text(wnd(), t);
}
fn menu_conta(p: POINT) {
    let Some(c) = conta_sel() else { return };
    let mut items = vec![Item::new(tr_pick("Copiar Usuário", "Copy User Name"), 1), Item::new(tr_pick("Copiar Senha", "Copy Password"), 2)];
    if !c.totp.is_empty() {
        items.push(Item::new(tr_pick("Copiar Código de Verificação", "Copy Verification Code"), 3));
    }
    if !c.site.is_empty() {
        items.push(Item::new(tr_pick("Abrir Site", "Open Website"), 4));
    }
    items.push(Item::sep());
    if c.apagado != 0 {
        items.push(Item::new(tr_pick("Recuperar", "Recover"), 6));
    } else {
        items.push(Item::new(tr_pick("Apagar", "Delete"), 5));
    }
    match ctxmenu::show_items(wnd(), p, &items) {
        1 => copiar(&c.usuario),
        2 => copiar(&c.senha),
        3 => copiar(&codigo(&c.totp, segundos()).unwrap_or_default().replace(' ', "")),
        4 => abrir_site(&c.site),
        5 => apagar_sel(),
        6 => {
            restaurar(&c);
            recarregar();
        }
        _ => {}
    }
    invalidate();
}
fn abrir_site(s: &str) {
    let s = s.split([',', ' ']).next().unwrap_or("").trim();
    if s.is_empty() {
        return;
    }
    let url = if s.contains("://") { s.to_string() } else { format!("https://{s}") };
    let _ = shell_open(&url, None);
}
fn apagar_sel() {
    let Some(c) = conta_sel() else { return };
    if c.apagado != 0 {
        let q = tr_pick("Apagar “{}” de vez? Isso não pode ser desfeito.", "Delete “{}” permanently? This can’t be undone.").replace("{}", &c.nome());
        if message_box(&q, &tr_pick("Senhas", "Passwords"), MB_OKCANCEL | MB_ICONWARNING) == IDOK {
            apagar_de_vez(&c);
        }
    } else {
        let q = tr_pick("Apagar a senha de “{}”? Ela fica em Apagadas por 30 dias e some do Safari.", "Delete the password for “{}”? It stays in Deleted for 30 days and is removed from Safari.").replace("{}", &c.nome());
        if message_box(&q, &tr_pick("Senhas", "Passwords"), MB_OKCANCEL | MB_ICONWARNING) != IDOK {
            return;
        }
        apagar(&c);
    }
    a().editando = false;
    a().sel = Sel::Nada;
    recarregar();
    invalidate();
}
fn importar() {
    let Some(f) = pick_file(false, &[("CSV", "*.csv")], Some("csv"), None) else { return };
    let Ok(b) = std::fs::read(&f) else { return };
    let s = String::from_utf8_lossy(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b)).into_owned();
    let mut linhas = s.lines();
    let Some(cab) = linhas.next() else { return };
    let campos = |l: &str| -> Vec<String> {
        let (mut v, mut cur, mut aspas) = (Vec::new(), String::new(), false);
        let mut it = l.chars().peekable();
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
    };
    let cab: Vec<String> = campos(cab).iter().map(|x| x.trim().to_lowercase()).collect();
    let col = |n: &[&str]| cab.iter().position(|c| n.contains(&c.as_str()));
    let (Some(cu), Some(cs)) = (col(&["url", "origin", "website", "login_uri"]), col(&["password", "login_password"])) else {
        message_box(&tr_pick("O arquivo não parece uma exportação de senhas (faltam as colunas url e password).", "This file doesn’t look like a password export (the url and password columns are missing)."), &tr_pick("Senhas", "Passwords"), MB_OK | MB_ICONWARNING);
        return;
    };
    let (cn, ct, cno) = (col(&["username", "login_username", "user"]), col(&["name", "title"]), col(&["note", "notes", "extra"]));
    let existentes = carregar();
    let mut n = 0;
    for l in linhas {
        let f = campos(l);
        let url = f.get(cu).cloned().unwrap_or_default();
        let senha = f.get(cs).cloned().unwrap_or_default();
        if senha.is_empty() {
            continue;
        }
        let site = url.split("://").nth(1).unwrap_or(&url).split(['/', '?', '#']).next().unwrap_or("").trim_start_matches("www.").to_lowercase();
        let usuario = cn.and_then(|k| f.get(k).cloned()).unwrap_or_default();
        if existentes.iter().any(|x| x.site == site && x.usuario == usuario && x.senha == senha) {
            continue;
        }
        let c = Conta { id: novo_id(), titulo: ct.and_then(|k| f.get(k).cloned()).unwrap_or_default(), site, usuario, senha, notas: cno.and_then(|k| f.get(k).cloned()).unwrap_or_default(), mudado: agora(), ..Default::default() };
        if salvar(&c) {
            n += 1;
        }
    }
    recarregar();
    message_box(&format!("{} {n}", tr_pick("Senhas importadas:", "Passwords imported:")), &tr_pick("Senhas", "Passwords"), MB_OK | MB_ICONINFORMATION);
    invalidate();
}
fn exportar() {
    let q = tr_pick("O arquivo exportado não é cifrado: qualquer pessoa que o abrir verá as senhas. Exportar mesmo assim?", "The exported file isn’t encrypted: anyone who opens it can read your passwords. Export anyway?");
    if message_box(&q, &tr_pick("Senhas", "Passwords"), MB_OKCANCEL | MB_ICONWARNING) != IDOK {
        return;
    }
    let Some(dest) = pick_file(true, &[("CSV", "*.csv")], Some("Passwords.csv"), None) else { return };
    let aspas = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    let mut out = String::from("Title,URL,Username,Password,Notes,OTPAuth\r\n");
    for c in a().contas.iter().filter(|c| c.apagado == 0) {
        let url = if c.site.is_empty() { String::new() } else { format!("https://{}/", c.site) };
        out += &format!("{},{},{},{},{},{}\r\n", aspas(&c.nome()), aspas(&url), aspas(&c.usuario), aspas(&c.senha), aspas(&c.notas), aspas(&c.totp));
    }
    let _ = std::fs::write(dest, out);
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let s_ = sc();
        if (WM_MOUSEFIRST..=WM_MOUSELAST).contains(&m) || m == WM_KEYDOWN {
            a().ultimo_uso = segundos();
        }
        match m {
            WM_PAINT => return wm_paint(h, paint),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                on_size(l);
                if w_.0 as u32 == SIZE_MINIMIZED {
                    trancar();
                }
            }
            WM_DPICHANGED => on_dpi(w_, l),
            WM_SETTINGCHANGE => invalidate(),
            m_ if m_ == WM_APP + 77 => field_close(),
            WM_DESTRAVOU => {
                a().destravando = false;
                match w_.0 {
                    1 => {
                        a().travado = false;
                        a().ultimo_uso = segundos();
                        recarregar();
                    }
                    2 => pedir_senha_da_conta(),
                    _ => {}
                }
                invalidate();
            }
            WM_TIMER if w_.0 == T_TICK => {
                if !a().travado && segundos().saturating_sub(a().ultimo_uso) > TRANCA_SEG {
                    trancar();
                }
                // os códigos de verificação mudam a cada 30 s
                if !a().travado && (a().cat == Cat::Codigos || conta_sel().map(|c| !c.totp.is_empty()).unwrap_or(false)) {
                    invalidate();
                }
            }
            WM_CTLCOLOREDIT => {
                let bg = if leo() { colorref(255, 255, 255) } else if dark() { colorref(50, 50, 52) } else { colorref(240, 240, 242) };
                return field_colors(comum::windows::Win32::Graphics::Gdi::HDC(w_.0 as *mut _), bg);
            }
            WM_COMMAND if hiword(w_.0) == 0x0300 && BUSCANDO.load(std::sync::atomic::Ordering::Relaxed) => {
                let fh = app2d::s().field.h;
                if !fh.0.is_null() {
                    let n = GetWindowTextLengthW(fh);
                    let mut buf = vec![0u16; n as usize + 1];
                    let got = GetWindowTextW(fh, &mut buf);
                    a().busca = String::from_utf16_lossy(&buf[..got as usize]);
                    a().scroll = 0.0;
                    invalidate();
                }
            }
            WM_MOUSEWHEEL => {
                let n = itens().len() as f32;
                let passo = if leo() { 18.0 } else { ROW };
                let mx = (n * passo - (size().height - BARRA - 40.0)).max(0.0);
                a().scroll = (a().scroll - wheel_delta(w_) / 120.0 * 60.0).clamp(0.0, mx);
                invalidate();
            }
            WM_LBUTTONDOWN | WM_RBUTTONUP | WM_LBUTTONDBLCLK => {
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                if !app2d::s().field.h.0.is_null() {
                    field_close();
                }
                let Some(ht) = a().hits.iter().rev().find(|ht| in_rect(&ht.r, x, y)).copied() else { return LRESULT(0) };
                if a().travado && ht.kind != 7 {
                    return LRESULT(0);
                }
                if m == WM_RBUTTONUP {
                    if ht.kind == 2 {
                        if let Some(s) = itens().get(ht.arg as usize).copied() {
                            a().sel = s;
                            invalidate();
                            if matches!(s, Sel::Conta(_)) {
                                menu_conta(to_screen(h, get_x_lparam(l), get_y_lparam(l)));
                            }
                        }
                    }
                    return LRESULT(0);
                }
                match ht.kind {
                    1 => {
                        a().cat = CATS[ht.arg as usize];
                        a().sel = Sel::Nada;
                        a().scroll = 0.0;
                        a().editando = false;
                        a().mostrar = false;
                        // a primeira da lista fica escolhida, como no Mac
                        if let Some(s) = itens().first().copied() {
                            a().sel = s;
                        }
                    }
                    2 => {
                        if let Some(s) = itens().get(ht.arg as usize).copied() {
                            if a().sel != s {
                                a().mostrar = false;
                                a().editando = false;
                            }
                            a().sel = s;
                        }
                    }
                    3 => {
                        editar_campo(ht.arg);
                        return LRESULT(0);
                    }
                    4 => {
                        BUSCANDO.store(true, std::sync::atomic::Ordering::Relaxed);
                        let r = ht.r;
                        let q = a().busca.clone();
                        let ins = if leo() { 26.0 } else { 30.0 };
                        field_open(rf(r.left + ins, r.top + 3.0, r.right - 8.0, r.bottom - 3.0), &q, 13.0, false, |t, tecla| {
                            BUSCANDO.store(false, std::sync::atomic::Ordering::Relaxed);
                            a().busca = if tecla == VK_ESCAPE.0 as i32 { String::new() } else { t };
                            invalidate();
                        });
                        return LRESULT(0);
                    }
                    5 => a().editando = !a().editando,
                    6 => nova(),
                    7 => destrancar(),
                    8 => {
                        // clicar num valor copia (como no Mac: "Copiar Usuário")
                        if let Some(c) = conta_sel() {
                            match ht.arg {
                                1 => copiar(&c.usuario),
                                5 => copiar(&codigo(&c.totp, segundos()).unwrap_or_default().replace(' ', "")),
                                _ => {}
                            }
                        }
                    }
                    9 => {
                        // a senha: o primeiro clique mostra, o segundo copia
                        if a().mostrar {
                            match a().sel {
                                Sel::Conta(i) => copiar(&a().contas[i].senha.clone()),
                                Sel::Rede(i) => {
                                    if let Some(s) = a().wifi.as_ref().unwrap()[i].senha.clone() {
                                        copiar(&s);
                                    }
                                }
                                _ => {}
                            }
                        }
                        a().mostrar = !a().mostrar;
                    }
                    10 => {
                        if let Some(c) = conta_sel() {
                            restaurar(&c);
                            recarregar();
                        }
                    }
                    11 => apagar_sel(),
                    12 => {
                        if let Some(c) = conta_sel() {
                            abrir_site(&c.site);
                        }
                    }
                    14 => trancar(),
                    15 => {
                        let _ = shell_open("ms-settings:savedpasskeys", None);
                    }
                    _ => {}
                }
                invalidate();
            }
            WM_KEYDOWN => {
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                if a().travado {
                    if VIRTUAL_KEY(w_.0 as u16) == VK_RETURN {
                        destrancar();
                    }
                    return LRESULT(0);
                }
                match VIRTUAL_KEY(w_.0 as u16) {
                    VK_UP | VK_DOWN => {
                        let its = itens();
                        let pos = its.iter().position(|s| *s == a().sel);
                        let d = if VIRTUAL_KEY(w_.0 as u16) == VK_UP { -1 } else { 1 };
                        let n = pos.map(|p| p as i32 + d).unwrap_or(0).clamp(0, its.len() as i32 - 1);
                        if let Some(s) = its.get(n as usize) {
                            a().sel = *s;
                            a().mostrar = false;
                        }
                        invalidate();
                    }
                    VK_DELETE | VK_BACK => apagar_sel(),
                    k if ctrl && k.0 as u8 == b'N' => nova(),
                    k if ctrl && k.0 as u8 == b'L' => trancar(),
                    k if ctrl && k.0 as u8 == b'F' => {
                        if let Some(ht) = a().hits.iter().find(|x| x.kind == 4).copied() {
                            post(h, WM_LBUTTONDOWN, 0, (((ht.r.top + 4.0) * s_) as isize) << 16 | ((ht.r.left + 40.0) * s_) as isize);
                        }
                    }
                    k if ctrl && shift && k.0 as u8 == b'C' => {
                        if let Some(c) = conta_sel() {
                            copiar(&c.senha);
                        }
                    }
                    k if ctrl && k.0 as u8 == b'C' => {
                        if let Some(c) = conta_sel() {
                            copiar(&c.usuario);
                        }
                    }
                    k if ctrl && k.0 as u8 == b'I' => importar(),
                    k if ctrl && k.0 as u8 == b'E' => exportar(),
                    _ => {}
                }
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, w_, l),
        }
        LRESULT(0)
    }
}

fn main() {
    if !app2d::init() {
        std::process::exit(1);
    }
    // --demo: abre destrancado com contas de exemplo (fotos e testes; não lê nem grava o cofre)
    let demo = tem_arg("--demo");
    *A.get() = Some(St { contas: Vec::new(), pks: None, wifi: None, cat: Cat::Todas, sel: Sel::Nada, busca: String::new(), travado: !demo, destravando: false, ultimo_uso: segundos(), mostrar: false, editando: false, hits: Vec::new(), scroll: 0.0 });
    if demo {
        let ex = |t: &str, s: &str, u: &str, p: &str, otp: &str| Conta { id: novo_id(), titulo: t.into(), site: s.into(), usuario: u.into(), senha: p.into(), totp: otp.into(), mudado: agora() - 86400 * 12, ..Default::default() };
        a().contas = vec![
            ex("Apple", "apple.com", "jane@icloud.com", "pxkfjw-Rnb3qd-vycmlt", "JBSWY3DPEHPK3PXP"),
            ex("GitHub", "github.com", "janedev", "hunter22", ""),
            ex("Netflix", "netflix.com", "jane@example.com", "tuqwhz-9Kmd4e-pazvrb", ""),
            ex("Reddit", "reddit.com", "jane_r", "hunter22", ""),
            ex("Spotify", "spotify.com", "jane@example.com", "Lwnz7e-hcvqdk-ytrbam", "GEZDGNBVGY3TQOJQ"),
        ];
        a().pks = Some(Vec::new());
        a().wifi = Some(vec![Rede { ssid: "Home".into(), senha: Some("correct-horse-battery".into()), seguranca: "WPA2 Personal".into() }]);
        a().sel = Sel::Conta(0);
    }
    set_bar_wanted(BARRA);
    let Some(h) = create_main("SenhasJanela", &tr_pick("Senhas", "Passwords"), proc_, 1040, 660) else { std::process::exit(1) };
    unsafe {
        SetTimer(h, T_TICK, 1000, None);
    }
    show(h, SW_SHOWNORMAL);
    // pede o Windows Hello logo ao abrir, como o Senhas do Mac pede o Touch ID
    if !demo && !modo_foto() {
        destrancar();
    }
    // a lista de chaves-senha e de redes demora um pouco: vem depois que a janela aparece
    std::process::exit(app2d::run());
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn totp_rfc6238() {
        // os vetores do apêndice B (SHA-1): a chave é "12345678901234567890"
        let k = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        assert_eq!(codigo(k, 59).unwrap(), "287 082");
        assert_eq!(codigo(k, 1111111109).unwrap(), "081 804");
        assert_eq!(codigo(k, 2000000000).unwrap(), "279 037");
        assert_eq!(codigo(&format!("otpauth://totp/x?secret={k}&issuer=y"), 59).unwrap(), "287 082");
    }
    #[test]
    fn senhas_fracas() {
        assert!(fraca("hunter22"));
        assert!(fraca("abc"));
        assert!(!fraca("pxkfjw-Rnb3qd-vycmlt"));
        let f = senha_forte();
        assert_eq!(f.len(), 20);
        assert!(!fraca(&f));
    }
}
