//! Tradução dentro da página (como a do Safari): os textos da página são trocados no lugar, sem sair do site, e
//! "Mostrar Original" devolve. Uma faixa embaixo da barra oferece sozinha quando a página está em outro idioma que
//! não o do WacOS. O texto só vai para o serviço quando o usuário pede.
//!
//! O motor não traz tradutor. O serviço é o do usuário (Ajustes > Avançado > Tradução): DeepL (o plano grátis dá
//! 500 mil caracteres por mês) ou Microsoft Translator (2 milhões por mês grátis), com a chave dele, guardada cifrada
//! com o DPAPI. Sem chave, "Traduzir" abre a página pelo Google Tradutor (sai do site, como antes).

use comum::windows::core::*;
use comum::windows::Win32::Foundation::HWND;
use comum::windows::Win32::Globalization::GetLocaleInfoEx;
use comum::windows::Win32::Networking::WinHttp::*;
use comum::*;
use serde_json::{json, Value};

use crate::texto::t;
use crate::{a, dados};

/// estado da tradução numa aba (Aba::traducao)
pub const NADA: u8 = 0;
pub const OFERECIDA: u8 = 1;
pub const TRADUZINDO: u8 = 2;
pub const TRADUZIDA: u8 = 3;
/// o usuário fechou a faixa: não oferece de novo nesta página
pub const DISPENSADA: u8 = 9;

/// o idioma do WacOS como código curto (pt, en, zh-tw...)
fn idioma_destino() -> String {
    comum::idioma::code().to_ascii_lowercase()
}
/// "ja-JP" -> "ja"; "zh-Hant-TW" -> "zh-tw"; "zh-CN" -> "zh"
fn idioma_curto(l: &str) -> String {
    let l = l.trim().to_ascii_lowercase().replace('_', "-");
    if l.starts_with("zh") {
        return if l.contains("hant") || l.ends_with("-tw") || l.ends_with("-hk") || l.ends_with("-mo") { "zh-tw".into() } else { "zh".into() };
    }
    l.split('-').next().unwrap_or("").to_string()
}
/// o nome do idioma como o Windows escreve ("japonês")
pub fn nome_do_idioma(code: &str) -> String {
    let loc = if code == "zh-tw" { "zh-TW".to_string() } else { code.to_string() };
    let mut buf = [0u16; 128];
    let n = unsafe { GetLocaleInfoEx(pc(&wz(&loc)), 0x6F /* LOCALE_SLOCALIZEDLANGUAGENAME */, Some(&mut buf)) };
    if n > 1 {
        String::from_utf16_lossy(&buf[..(n - 1) as usize])
    } else {
        code.to_string()
    }
}

/// página carregada: em que idioma ela está? Se não for o do WacOS, a faixa oferece traduzir
pub fn detectar(id: u32) {
    if !a().ajustes.traduzir_oferecer {
        return;
    }
    let Some(wv) = a().aba(id).filter(|t| !t.inicio && t.url.starts_with("http")).and_then(|t| t.wv.clone()) else { return };
    let js = "(document.documentElement.lang||(document.querySelector('meta[http-equiv=\"content-language\" i]')||{}).content||'').slice(0,16)";
    crate::web::script(&wv, js, move |r| {
        let lang = idioma_curto(&serde_json::from_str::<String>(&r).unwrap_or_default());
        if let Some(tb) = a().aba_mut(id) {
            tb.idioma = lang.clone();
            if !lang.is_empty() && lang != idioma_destino() && tb.traducao == NADA {
                tb.traducao = OFERECIDA;
                crate::posicionar();
                crate::invalidar();
            }
        }
    });
}

/// junta os textos da página (nós de texto visíveis, fora de código e campos) e guarda os nós em window.__sfTr
const COLETA_JS: &str = r#"(()=>{const pular=/^(SCRIPT|STYLE|NOSCRIPT|CODE|PRE|TEXTAREA|INPUT|SELECT|OPTION|SVG|MATH|KBD|SAMP|VAR|TEMPLATE)$/;
const ok=n=>{for(let e=n.parentElement;e;e=e.parentElement){if(pular.test(e.tagName)||e.isContentEditable||(e.getAttribute&&(e.getAttribute('translate')==='no'||e.classList.contains('notranslate'))))return false}return true};
const w=document.createTreeWalker(document.body||document.documentElement,NodeFilter.SHOW_TEXT);const nos=[],orig=[];let total=0;
while(w.nextNode()&&nos.length<4000&&total<150000){const n=w.currentNode,s=n.nodeValue;if(s&&s.trim().length>1&&/\p{L}/u.test(s)&&ok(n)){nos.push(n);orig.push(s);total+=s.length}}
window.__sfTr={nos,orig};return JSON.stringify(orig.map(s=>s.trim()))})()"#;
/// "Mostrar Original"
const ORIGINAL_JS: &str = "(()=>{const t=window.__sfTr;if(t)t.nos.forEach((n,i)=>{n.nodeValue=t.orig[i]})})()";

/// a chave do serviço (DPAPI, fora do perfil: vale para todos)
fn arquivo_chave() -> std::path::PathBuf {
    dados::pasta().join("traducao.dat")
}
pub fn chave() -> String {
    std::fs::read(arquivo_chave()).ok().and_then(|b| crate::senhas::dpapi_abrir(&b)).map(|b| String::from_utf8_lossy(&b).trim().to_string()).unwrap_or_default()
}
pub fn guardar_chave(k: &str) {
    let k = k.trim();
    if k.is_empty() {
        let _ = std::fs::remove_file(arquivo_chave());
    } else if let Some(c) = crate::senhas::dpapi_cifrar(k.as_bytes()) {
        let _ = std::fs::write(arquivo_chave(), c);
    }
}

/// a faixa ou Visualizar > Traduzir Página
pub fn traduzir(id: u32) {
    let Some((wv, url)) = a().aba(id).filter(|t| !t.inicio && t.url.starts_with("http")).and_then(|t| t.wv.clone().map(|w| (w, t.url.clone()))) else { return };
    let servico = a().ajustes.traducao_servico.clone();
    let k = chave();
    if servico.is_empty() || k.is_empty() {
        // sem serviço configurado: a página pelo Google Tradutor (sai do site)
        let destino = idioma_destino();
        let tl = if destino.starts_with("zh") { comum::idioma::locale().to_string() } else { destino };
        crate::ir_para(&format!("https://translate.google.com/translate?sl=auto&tl={tl}&u={}", dados::codifica(&url)));
        return;
    }
    if let Some(tb) = a().aba_mut(id) {
        tb.traducao = TRADUZINDO;
    }
    crate::posicionar();
    crate::invalidar();
    let regiao = a().ajustes.traducao_regiao.clone();
    let h = a().hwnd.0 as isize;
    crate::web::script(&wv, COLETA_JS, move |r| {
        let textos: Vec<String> = serde_json::from_str::<String>(&r).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        if textos.is_empty() {
            crate::web::postar(crate::web::Ev::Traduzido(id, 0, Vec::new(), true));
            return;
        }
        std::thread::spawn(move || {
            let destino = idioma_destino();
            // lotes de até 50 textos e 20 mil caracteres (os dois serviços aceitam)
            let mut i0 = 0;
            while i0 < textos.len() {
                let mut fim = i0;
                let mut soma = 0;
                while fim < textos.len() && fim - i0 < 50 && soma + textos[fim].len() < 20_000 {
                    soma += textos[fim].len();
                    fim += 1;
                }
                fim = fim.max(i0 + 1);
                let lote = &textos[i0..fim];
                let feito = if servico == "deepl" { deepl(&k, lote, &destino) } else { microsoft(&k, &regiao, lote, &destino) };
                let ultimo = fim >= textos.len();
                match feito {
                    Some(v) if v.len() == lote.len() => crate::web::postar_em(HWND(h as *mut _), crate::web::Ev::Traduzido(id, i0, v, ultimo)),
                    _ => {
                        crate::web::postar_em(HWND(h as *mut _), crate::web::Ev::Traduzido(id, i0, Vec::new(), true));
                        crate::web::postar_em(HWND(h as *mut _), crate::web::Ev::ErroTraducao(id));
                        return;
                    }
                }
                i0 = fim;
            }
        });
    });
}
/// um lote traduzido chegou: troca os textos na página
pub fn aplicar(id: u32, i0: usize, v: &[String], fim: bool) {
    let Some(wv) = a().aba(id).and_then(|t| t.wv.clone()) else { return };
    if !v.is_empty() {
        let js = format!(
            "((i0,v)=>{{const t=window.__sfTr;if(!t)return;v.forEach((s,k)=>{{const n=t.nos[i0+k],o=t.orig[i0+k];if(!n)return;n.nodeValue=o.match(/^\\s*/)[0]+s+o.match(/\\s*$/)[0]}})}})({i0},{})",
            Value::from(v.to_vec())
        );
        crate::web::script(&wv, &js, |_| {});
    }
    if fim {
        if let Some(tb) = a().aba_mut(id) {
            if tb.traducao == TRADUZINDO {
                tb.traducao = TRADUZIDA;
            }
        }
        crate::invalidar();
    }
}
pub fn erro(id: u32) {
    if let Some(tb) = a().aba_mut(id) {
        tb.traducao = OFERECIDA;
    }
    crate::invalidar();
    comum::app2d::message_box(&t("The page couldn't be translated. Check the translation service and key in Settings > Advanced."), "Safari", comum::windows::Win32::UI::WindowsAndMessaging::MB_OK | comum::windows::Win32::UI::WindowsAndMessaging::MB_ICONWARNING);
}
pub fn original(id: u32) {
    if let Some(tb) = a().aba_mut(id) {
        tb.traducao = OFERECIDA;
        if let Some(wv) = tb.wv.clone() {
            crate::web::script(&wv, ORIGINAL_JS, |_| {});
        }
    }
    crate::invalidar();
}
pub fn dispensar(id: u32) {
    if let Some(tb) = a().aba_mut(id) {
        tb.traducao = DISPENSADA;
    }
    crate::posicionar();
    crate::invalidar();
}

// ------------------------------------------------------------------ os serviços
fn deepl(chave: &str, textos: &[String], destino: &str) -> Option<Vec<String>> {
    let alvo = match destino {
        "pt" => "PT-BR".to_string(),
        "en" => "EN-US".to_string(),
        "zh" => "ZH-HANS".to_string(),
        "zh-tw" => "ZH-HANT".to_string(),
        o => o.to_ascii_uppercase(),
    };
    let host = if chave.ends_with(":fx") { "api-free.deepl.com" } else { "api.deepl.com" };
    let corpo = json!({ "text": textos, "target_lang": alvo }).to_string();
    let r = post(host, "/v2/translate", &format!("Authorization: DeepL-Auth-Key {chave}\r\nContent-Type: application/json\r\n"), corpo.as_bytes())?;
    let v: Value = serde_json::from_slice(&r).ok()?;
    v.get("translations")?.as_array()?.iter().map(|x| x.get("text").and_then(|s| s.as_str()).map(str::to_string)).collect()
}
fn microsoft(chave: &str, regiao: &str, textos: &[String], destino: &str) -> Option<Vec<String>> {
    let alvo = match destino {
        "zh" => "zh-Hans",
        "zh-tw" => "zh-Hant",
        o => o,
    };
    let corpo = Value::Array(textos.iter().map(|s| json!({ "Text": s })).collect()).to_string();
    let mut cab = format!("Ocp-Apim-Subscription-Key: {chave}\r\nContent-Type: application/json; charset=UTF-8\r\n");
    if !regiao.trim().is_empty() {
        cab.push_str(&format!("Ocp-Apim-Subscription-Region: {}\r\n", regiao.trim()));
    }
    let r = post("api.cognitive.microsofttranslator.com", &format!("/translate?api-version=3.0&to={alvo}"), &cab, corpo.as_bytes())?;
    let v: Value = serde_json::from_slice(&r).ok()?;
    v.as_array()?.iter().map(|x| x.pointer("/translations/0/text").and_then(|s| s.as_str()).map(str::to_string)).collect()
}

/// POST por HTTPS (WinHTTP); devolve o corpo só com resposta 2xx
pub(crate) fn post(host: &str, caminho: &str, cabecalhos: &str, corpo: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let ses = WinHttpOpen(w!("Safari"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        if ses.is_null() {
            return None;
        }
        let _ = WinHttpSetTimeouts(ses, 8000, 8000, 20000, 30000);
        let con = WinHttpConnect(ses, pc(&wz(host)), INTERNET_DEFAULT_HTTPS_PORT, 0);
        let mut saida = None;
        if !con.is_null() {
            let req = WinHttpOpenRequest(con, w!("POST"), pc(&wz(caminho)), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE);
            if !req.is_null() {
                let cab: Vec<u16> = cabecalhos.encode_utf16().collect();
                if WinHttpSendRequest(req, Some(&cab), Some(corpo.as_ptr() as *const _), corpo.len() as u32, corpo.len() as u32, 0).is_ok() && WinHttpReceiveResponse(req, std::ptr::null_mut()).is_ok() {
                    let mut status = 0u32;
                    let mut tam = 4u32;
                    let _ = WinHttpQueryHeaders(req, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut u32 as *mut _), &mut tam, std::ptr::null_mut());
                    let mut body = Vec::new();
                    let mut disp = 0u32;
                    while WinHttpQueryDataAvailable(req, &mut disp).is_ok() && disp > 0 && body.len() < 8 * 1024 * 1024 {
                        let mut pedaco = vec![0u8; disp as usize];
                        let mut lido = 0u32;
                        if WinHttpReadData(req, pedaco.as_mut_ptr() as *mut _, disp, &mut lido).is_err() || lido == 0 {
                            break;
                        }
                        body.extend_from_slice(&pedaco[..lido as usize]);
                    }
                    if (200..300).contains(&status) {
                        saida = Some(body);
                    }
                }
                let _ = WinHttpCloseHandle(req);
            }
            let _ = WinHttpCloseHandle(con);
        }
        let _ = WinHttpCloseHandle(ses);
        saida
    }
}

#[cfg(test)]
mod testes {
    #[test]
    fn idiomas() {
        assert_eq!(super::idioma_curto("ja-JP"), "ja");
        assert_eq!(super::idioma_curto("zh-Hant-TW"), "zh-tw");
        assert_eq!(super::idioma_curto("zh_CN"), "zh");
        assert_eq!(super::idioma_curto("EN"), "en");
    }
}
