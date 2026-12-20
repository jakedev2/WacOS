//! O campo de endereço faz mais do que ir a sites (como o do Chrome, do Firefox e do Safari):
//!
//! - calculadora: "2*(3+4)^2", "15% de 80", "sqrt 2" -> a resposta na 1ª sugestão (Enter copia);
//! - conversões de unidade: "10 km em mi", "70 kg to lb", "30 c em f";
//! - atalhos de busca com "@" (como no Firefox e no Chrome): "@w gato" busca na Wikipédia, "@yt música" no YouTube,
//!   "@gh rust" no GitHub...;
//! - "Ir para a Aba": as abas abertas que batem com o texto;
//! - comandos: ">" e o nome ("> downloads", "> janela privada"), como o Ctrl+Shift+P/Ctrl+K dos outros. Ctrl+Shift+A
//!   (a busca de abas do Chrome) abre o campo.
//!
//! As sugestões especiais usam endereços internos que só o Safari entende (`safari-aba:`, `safari-calc:`,
//! `safari-cmd:`); `usar` decide o que fazer com cada uma.

use crate::cmd;
use crate::texto::t;
use crate::{a, dados};

// ------------------------------------------------------------------ calculadora
struct Conta<'a> {
    s: &'a [u8],
    i: usize,
}
impl Conta<'_> {
    fn espaco(&mut self) {
        while self.i < self.s.len() && self.s[self.i] == b' ' {
            self.i += 1;
        }
    }
    fn ve(&mut self, c: u8) -> bool {
        self.espaco();
        if self.i < self.s.len() && self.s[self.i] == c {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn soma(&mut self) -> Option<f64> {
        let mut v = self.produto()?;
        loop {
            if self.ve(b'+') {
                v += self.produto()?;
            } else if self.ve(b'-') {
                v -= self.produto()?;
            } else {
                return Some(v);
            }
        }
    }
    fn produto(&mut self) -> Option<f64> {
        let mut v = self.potencia()?;
        loop {
            if self.ve(b'*') || self.ve(b'x') {
                v *= self.potencia()?;
            } else if self.ve(b'/') {
                let d = self.potencia()?;
                if d == 0.0 {
                    return None;
                }
                v /= d;
            } else {
                return Some(v);
            }
        }
    }
    fn potencia(&mut self) -> Option<f64> {
        let b = self.unario()?;
        if self.ve(b'^') {
            let e = self.potencia()?; // à direita: 2^3^2 = 2^9
            return Some(b.powf(e));
        }
        Some(b)
    }
    fn unario(&mut self) -> Option<f64> {
        if self.ve(b'-') {
            return Some(-self.unario()?);
        }
        if self.ve(b'+') {
            return self.unario();
        }
        let mut v = self.atomo()?;
        // 50% = 0,5 (e "15% de 80" vira 15 % × 80)
        if self.ve(b'%') {
            v /= 100.0;
        }
        Some(v)
    }
    fn atomo(&mut self) -> Option<f64> {
        self.espaco();
        if self.ve(b'(') {
            let v = self.soma()?;
            return self.ve(b')').then_some(v);
        }
        let ini = self.i;
        while self.i < self.s.len() && (self.s[self.i].is_ascii_alphabetic()) {
            self.i += 1;
        }
        if self.i > ini {
            let nome = std::str::from_utf8(&self.s[ini..self.i]).ok()?.to_ascii_lowercase();
            return match nome.as_str() {
                "pi" => Some(std::f64::consts::PI),
                "e" => Some(std::f64::consts::E),
                "sqrt" | "raiz" => Some(self.unario()?.sqrt()),
                "sin" | "sen" => Some(self.unario()?.to_radians().sin()),
                "cos" => Some(self.unario()?.to_radians().cos()),
                "tan" => Some(self.unario()?.to_radians().tan()),
                "log" => Some(self.unario()?.log10()),
                "ln" => Some(self.unario()?.ln()),
                _ => None,
            };
        }
        let ini = self.i;
        while self.i < self.s.len() && (self.s[self.i].is_ascii_digit() || self.s[self.i] == b'.') {
            self.i += 1;
        }
        std::str::from_utf8(&self.s[ini..self.i]).ok()?.parse().ok()
    }
}
/// a conta do texto, se ele for uma conta (tem um operador e não é só um número)
pub fn calcular(texto: &str) -> Option<f64> {
    let t = texto.trim().trim_start_matches('=').trim();
    if t.is_empty() || t.len() > 200 || !t.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    // "15% de 80" / "15% of 80"
    let t = t.replace(" de ", " * ").replace(" of ", " * ").replace(',', ".").replace('×', "*").replace('÷', "/");
    let tem_operador = t.contains(['+', '*', '/', '^', '%', '(']) || t.trim_start_matches('-').contains('-') || ["sqrt", "raiz", "sin", "sen", "cos", "tan", "log", "ln", "pi"].iter().any(|f| t.to_ascii_lowercase().contains(f));
    if !tem_operador {
        return None;
    }
    let mut c = Conta { s: t.as_bytes(), i: 0 };
    let v = c.soma()?;
    c.espaco();
    (c.i == c.s.len() && v.is_finite()).then_some(v)
}
/// o número para mostrar (sem zeros sobrando; vírgula no português e nos idiomas que usam vírgula)
pub fn numero(v: f64) -> String {
    let s = if v.abs() >= 1e15 || (v != 0.0 && v.abs() < 1e-9) { format!("{v:e}") } else { format!("{:.10}", v).trim_end_matches('0').trim_end_matches('.').to_string() };
    let virgula = matches!(comum::idioma::code(), "pt" | "es" | "fr" | "de" | "it" | "ru" | "pl" | "tr" | "vi" | "sk");
    if virgula {
        s.replace('.', ",")
    } else {
        s
    }
}

// ------------------------------------------------------------------ conversões
/// (nomes, grandeza, quanto vale na unidade base)
const UNIDADES: &[(&[&str], u8, f64)] = &[
    (&["mm"], 0, 0.001),
    (&["cm"], 0, 0.01),
    (&["m", "metro", "metros", "meter", "meters"], 0, 1.0),
    (&["km"], 0, 1000.0),
    (&["in", "pol", "polegada", "polegadas", "inch", "inches"], 0, 0.0254),
    (&["ft", "pe", "pes", "pé", "pés", "foot", "feet"], 0, 0.3048),
    (&["yd", "jarda", "jardas", "yard", "yards"], 0, 0.9144),
    (&["mi", "milha", "milhas", "mile", "miles"], 0, 1609.344),
    (&["mg"], 1, 0.001),
    (&["g", "grama", "gramas", "gram", "grams"], 1, 1.0),
    (&["kg", "quilo", "quilos"], 1, 1000.0),
    (&["t", "ton", "tonelada", "toneladas"], 1, 1_000_000.0),
    (&["oz", "onça", "onças", "ounce", "ounces"], 1, 28.349523125),
    (&["lb", "lbs", "libra", "libras", "pound", "pounds"], 1, 453.59237),
    (&["ml"], 2, 0.001),
    (&["l", "litro", "litros", "liter", "liters"], 2, 1.0),
    (&["gal", "galao", "galão", "galoes", "galões", "gallon", "gallons"], 2, 3.785411784),
    (&["kmh", "km/h"], 3, 1.0),
    (&["mph"], 3, 1.609344),
    (&["ms", "m/s"], 3, 3.6),
    (&["b", "byte", "bytes"], 4, 1.0),
    (&["kb"], 4, 1024.0),
    (&["mb"], 4, 1024.0 * 1024.0),
    (&["gb"], 4, 1024.0 * 1024.0 * 1024.0),
    (&["tb"], 4, 1024.0 * 1024.0 * 1024.0 * 1024.0),
];
fn unidade(n: &str) -> Option<(u8, f64, &'static str)> {
    let n = n.trim().to_lowercase();
    UNIDADES.iter().find(|u| u.0.contains(&n.as_str())).map(|u| (u.1, u.2, u.0[0]))
}
/// "10 km em mi" / "70 kg to lb" / "30 c em f" -> (resultado, unidade)
pub fn converter(texto: &str) -> Option<(f64, String)> {
    let low = texto.trim().to_lowercase().replace(',', ".");
    let (de, para) = [" em ", " to ", " in ", " para ", " a ", " en ", " nach ", " =>", " -> "].iter().find_map(|s| low.split_once(s))?;
    let de = de.trim();
    let corte = de.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))?;
    let valor: f64 = de[..corte].trim().parse().ok()?;
    let (u1, u2) = (de[corte..].trim().trim_start_matches('°'), para.trim().trim_start_matches('°'));
    // temperatura: não é proporcional
    let temp = |u: &str| match u {
        "c" | "celsius" => Some('c'),
        "f" | "fahrenheit" => Some('f'),
        "k" | "kelvin" => Some('k'),
        _ => None,
    };
    if let (Some(a_), Some(b)) = (temp(u1), temp(u2)) {
        let c = match a_ {
            'c' => valor,
            'f' => (valor - 32.0) * 5.0 / 9.0,
            _ => valor - 273.15,
        };
        let r = match b {
            'c' => c,
            'f' => c * 9.0 / 5.0 + 32.0,
            _ => c + 273.15,
        };
        return Some((r, format!("°{}", b.to_ascii_uppercase())));
    }
    let (g1, k1, _) = unidade(u1)?;
    let (g2, k2, n2) = unidade(u2)?;
    (g1 == g2).then(|| (valor * k1 / k2, n2.to_string()))
}

// ------------------------------------------------------------------ atalhos de busca
/// (palavra, nome, endereço da busca)
pub fn atalhos() -> Vec<(&'static str, &'static str, String)> {
    let lang = comum::idioma::code().split('-').next().unwrap_or("en").to_string();
    vec![
        ("w", "Wikipedia", format!("https://{lang}.wikipedia.org/w/index.php?search=")),
        ("yt", "YouTube", "https://www.youtube.com/results?search_query=".into()),
        ("gh", "GitHub", "https://github.com/search?q=".into()),
        ("m", "Maps", "https://www.google.com/maps/search/".into()),
        ("i", "Images", "https://www.google.com/search?tbm=isch&q=".into()),
        ("g", "Google", "https://www.google.com/search?q=".into()),
        ("b", "Bing", "https://www.bing.com/search?q=".into()),
        ("d", "DuckDuckGo", "https://duckduckgo.com/?q=".into()),
        ("am", "Amazon", "https://www.amazon.com/s?k=".into()),
        ("r", "Reddit", "https://www.reddit.com/search/?q=".into()),
        ("so", "Stack Overflow", "https://stackoverflow.com/search?q=".into()),
    ]
}
/// "@w gato" -> (nome, endereço)
pub fn atalho_de(texto: &str) -> Option<(&'static str, String)> {
    let t = texto.trim_start().strip_prefix('@')?;
    let (k, resto) = t.split_once(' ')?;
    let resto = resto.trim();
    if resto.is_empty() {
        return None;
    }
    atalhos().into_iter().find(|x| x.0.eq_ignore_ascii_case(k)).map(|x| (x.1, format!("{}{}", x.2, dados::codifica(resto))))
}

// ------------------------------------------------------------------ comandos
pub fn comandos() -> Vec<(String, u16)> {
    vec![
        (t("New Window"), cmd::NOVA_JANELA),
        (t("New Private Window"), cmd::JANELA_PRIVADA),
        (t("New Tab"), cmd::NOVA_ABA),
        (t("Reopen Last Closed Tab"), cmd::REABRIR),
        (t("Show Downloads"), cmd::DOWNLOADS),
        (t("Show All History"), cmd::HISTORICO),
        (t("Clear History…"), cmd::LIMPAR_HIST),
        (t("Show Bookmarks"), cmd::VER_FAVORITOS),
        (t("Show Reading List"), cmd::VER_LEITURA),
        (t("Show Tab Overview"), cmd::VISAO_ABAS),
        (t("Show Reader"), cmd::LEITOR),
        (t("Translate Page"), cmd::TRADUZIR),
        (t("Take Screenshot of Page…"), cmd::CAPTURA_PAGINA),
        (t("Show QR Code for Page"), cmd::QR_CODE),
        (t("Summarize Page"), cmd::RESUMO),
        (t("Open in Split View"), cmd::DIVIDIR),
        (t("Browser Task Manager"), cmd::GERENCIADOR),
        (t("Export as PDF…"), cmd::EXPORTAR_PDF),
        (t("Print…"), cmd::IMPRIMIR),
        (t("Settings…"), cmd::AJUSTES),
        (t("Add to Dock…"), cmd::ADD_DOCK),
        (t("Merge All Windows"), cmd::JUNTAR),
        (t("Show Web Inspector"), cmd::INSPETOR),
        (t("Live Captions"), cmd::LEGENDAS),
    ]
}

/// as sugestões especiais para o texto digitado (antes das de sempre): (tipo, título, endereço)
/// tipo 5 = resposta (conta, conversão), 6 = atalho de busca, 7 = ir para a aba, 8 = comando
pub fn sugestoes(texto: &str) -> Vec<(u8, String, String)> {
    let mut v = Vec::new();
    let q = texto.trim();
    if q.is_empty() {
        return v;
    }
    if let Some(cmd_txt) = q.strip_prefix('>') {
        let c = cmd_txt.trim().to_lowercase();
        for (nome, id) in comandos() {
            if c.is_empty() || nome.to_lowercase().contains(&c) {
                v.push((8, nome, format!("safari-cmd:{id}")));
            }
            if v.len() >= 8 {
                break;
            }
        }
        return v;
    }
    if let Some(r) = calcular(q) {
        let s = numero(r);
        v.push((5, format!("= {s}"), format!("safari-calc:{s}")));
    } else if let Some((r, u)) = converter(q) {
        let s = format!("{} {u}", numero((r * 1e6).round() / 1e6));
        v.push((5, format!("= {s}"), format!("safari-calc:{s}")));
    }
    if let Some((nome, url)) = atalho_de(q) {
        let resto = q.split_once(' ').map(|x| x.1.trim()).unwrap_or("");
        // o atalho sozinho já vale no Enter (dados::para_url)
        v.push((6, format!("{} {nome}: {resto}", t("Search")), url));
    }
    // as abas abertas que batem com o texto (título ou endereço)
    let ql = q.to_lowercase();
    if ql.len() >= 2 {
        for tb in a().abas.iter().filter(|tb| !tb.inicio && tb.id != a().cur().id) {
            if tb.titulo.to_lowercase().contains(&ql) || tb.url.to_lowercase().contains(&ql) {
                let nome = if tb.titulo.is_empty() { dados::dominio(&tb.url) } else { tb.titulo.clone() };
                v.push((7, nome, format!("safari-aba:{}", tb.id)));
                if v.iter().filter(|x| x.0 == 7).count() >= 3 {
                    break;
                }
            }
        }
    }
    v
}

/// a sugestão escolhida (ou o texto do Enter): os endereços internos viram a ação; o resto, um endereço de verdade
pub fn usar(url: &str) -> bool {
    if let Some(id) = url.strip_prefix("safari-aba:").and_then(|x| x.parse::<u32>().ok()) {
        if let Some(i) = a().abas.iter().position(|t| t.id == id) {
            crate::mostrar_aba(i);
        }
        return true;
    }
    if let Some(s) = url.strip_prefix("safari-calc:") {
        let _ = comum::clipboard_set_text(a().hwnd, s.trim_start_matches("= "));
        return true;
    }
    if let Some(c) = url.strip_prefix("safari-cmd:").and_then(|x| x.parse::<u16>().ok()) {
        crate::comando(c);
        return true;
    }
    false
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn contas() {
        assert_eq!(calcular("2*(3+4)^2"), Some(98.0));
        assert_eq!(calcular("2^3^2"), Some(512.0));
        assert_eq!(calcular("15% de 80"), Some(12.0));
        assert_eq!(calcular("-3+5"), Some(2.0));
        assert_eq!(calcular("10/4"), Some(2.5));
        assert_eq!(calcular("1,5*2"), Some(3.0));
        assert_eq!(calcular("42"), None);
        assert_eq!(calcular("rust lang"), None);
        assert_eq!(calcular("1/0"), None);
        assert_eq!(calcular("sqrt 16"), Some(4.0));
    }
    #[test]
    fn conversoes() {
        let (v, u) = converter("10 km em mi").unwrap();
        assert!((v - 6.2137).abs() < 0.001 && u == "mi");
        let (v, _) = converter("30 c em f").unwrap();
        assert!((v - 86.0).abs() < 1e-9);
        assert!(converter("10 km em kg").is_none());
        assert!(atalho_de("@w gato").is_some());
        assert!(atalho_de("w gato").is_none());
        assert!(atalho_de("@w").is_none());
    }
}
