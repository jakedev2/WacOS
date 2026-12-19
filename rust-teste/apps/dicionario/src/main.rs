//! Dicionário (Dictionary): o verbete com pronúncia, classe gramatical e definições numeradas, os sinônimos e
//! antônimos (Tesauro) e o resumo da Wikipédia, como o Dictionary do Mac. As fontes ficam na barra: Tudo,
//! Dicionário, Tesauro e Wikipédia; voltar/avançar, A-/A+ e a busca (busca enquanto digita).
//!
//! Os dados vêm da Free Dictionary API (api.dictionaryapi.dev, verbetes do Wiktionary, em inglês) e do resumo da
//! Wikipédia em inglês: cada palavra buscada vai para esses dois serviços. Os verbetes já buscados ficam guardados
//! em %APPDATA%\Shell\dicionario-cache.txt e abrem sem rede.
//!
//! Leopard: a barra de metal com as abas de fonte embaixo dela, como no Dictionary do 10.5.
#![windows_subsystem = "windows"]

use std::collections::HashMap;
use std::sync::Mutex;

use comum::app2d::{self, *};
use comum::ctxmenu::{self, Item};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

const BARRA: f32 = 52.0;
const SB: f32 = 210.0;
const ABAS: f32 = 30.0; // Leopard: a faixa das abas
const WM_PRONTO: u32 = WM_APP + 5;
const T_DIGITAR: usize = 1;

// ---- JSON mínimo (só leitura)
#[derive(Clone, Debug)]
enum J {
    Nada,
    Num(f64),
    Bool(bool),
    Txt(String),
    Lista(Vec<J>),
    Obj(Vec<(String, J)>),
}
impl J {
    fn get(&self, k: &str) -> &J {
        static NADA: J = J::Nada;
        if let J::Obj(v) = self {
            for (kk, vv) in v {
                if kk == k {
                    return vv;
                }
            }
        }
        &NADA
    }
    fn lista(&self) -> &[J] {
        if let J::Lista(v) = self { v } else { &[] }
    }
    fn txt(&self) -> String {
        match self {
            J::Txt(s) => s.clone(),
            J::Num(n) => n.to_string(),
            J::Bool(b) => b.to_string(),
            _ => String::new(),
        }
    }
}
struct Leitor<'a> {
    s: &'a [u8],
    i: usize,
}
impl Leitor<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && (self.s[self.i] as char).is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn valor(&mut self, fundo: u32) -> Option<J> {
        if fundo > 64 {
            return None;
        }
        self.ws();
        let c = *self.s.get(self.i)?;
        match c {
            b'{' => {
                self.i += 1;
                let mut v = Vec::new();
                loop {
                    self.ws();
                    if self.s.get(self.i) == Some(&b'}') {
                        self.i += 1;
                        return Some(J::Obj(v));
                    }
                    let J::Txt(k) = self.valor(fundo + 1)? else { return None };
                    self.ws();
                    if self.s.get(self.i) != Some(&b':') {
                        return None;
                    }
                    self.i += 1;
                    let x = self.valor(fundo + 1)?;
                    v.push((k, x));
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {}
                        _ => return None,
                    }
                }
            }
            b'[' => {
                self.i += 1;
                let mut v = Vec::new();
                loop {
                    self.ws();
                    if self.s.get(self.i) == Some(&b']') {
                        self.i += 1;
                        return Some(J::Lista(v));
                    }
                    v.push(self.valor(fundo + 1)?);
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {}
                        _ => return None,
                    }
                }
            }
            b'"' => {
                self.i += 1;
                let mut out: Vec<u16> = Vec::new();
                let mut bytes: Vec<u8> = Vec::new();
                let flush = |bytes: &mut Vec<u8>, out: &mut Vec<u16>| {
                    out.extend(String::from_utf8_lossy(bytes).encode_utf16());
                    bytes.clear();
                };
                loop {
                    let c = *self.s.get(self.i)?;
                    self.i += 1;
                    match c {
                        b'"' => break,
                        b'\\' => {
                            let e = *self.s.get(self.i)?;
                            self.i += 1;
                            flush(&mut bytes, &mut out);
                            match e {
                                b'n' => out.push(10),
                                b't' => out.push(9),
                                b'r' => {}
                                b'b' | b'f' => {}
                                b'u' => {
                                    let h = std::str::from_utf8(self.s.get(self.i..self.i + 4)?).ok()?;
                                    out.push(u16::from_str_radix(h, 16).ok()?);
                                    self.i += 4;
                                }
                                x => out.push(x as u16),
                            }
                        }
                        x => bytes.push(x),
                    }
                }
                flush(&mut bytes, &mut out);
                Some(J::Txt(String::from_utf16_lossy(&out)))
            }
            b't' => {
                self.i += 4;
                Some(J::Bool(true))
            }
            b'f' => {
                self.i += 5;
                Some(J::Bool(false))
            }
            b'n' => {
                self.i += 4;
                Some(J::Nada)
            }
            _ => {
                let ini = self.i;
                while self.i < self.s.len() && matches!(self.s[self.i], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[ini..self.i]).ok()?.parse().ok().map(J::Num)
            }
        }
    }
}
fn json(s: &[u8]) -> Option<J> {
    Leitor { s, i: 0 }.valor(0)
}

// ---- o verbete
#[derive(Clone, Default)]
struct Sentido {
    classe: String,
    defs: Vec<(String, String)>, // definição, exemplo
    sin: Vec<String>,
    ant: Vec<String>,
}
#[derive(Clone, Default)]
struct Verbete {
    palavra: String,
    fonetica: String,
    sentidos: Vec<Sentido>,
    origem: String,
    wiki_titulo: String,
    wiki: String,
    rede_falhou: bool,
}
impl Verbete {
    fn tem_dicionario(&self) -> bool {
        !self.sentidos.is_empty()
    }
    fn tem_tesauro(&self) -> bool {
        self.sentidos.iter().any(|s| !s.sin.is_empty() || !s.ant.is_empty())
    }
    fn tem_wiki(&self) -> bool {
        !self.wiki.is_empty()
    }
    fn vazio(&self) -> bool {
        !self.tem_dicionario() && !self.tem_wiki()
    }
}

fn ler_dicionario(b: &[u8], v: &mut Verbete) {
    let Some(j) = json(b) else { return };
    for e in j.lista() {
        if v.palavra.is_empty() {
            v.palavra = e.get("word").txt();
        }
        if v.fonetica.is_empty() {
            v.fonetica = e.get("phonetic").txt();
            if v.fonetica.is_empty() {
                v.fonetica = e.get("phonetics").lista().iter().map(|p| p.get("text").txt()).find(|t| !t.is_empty()).unwrap_or_default();
            }
        }
        if v.origem.is_empty() {
            v.origem = e.get("origin").txt();
        }
        for m in e.get("meanings").lista() {
            let mut s = Sentido { classe: m.get("partOfSpeech").txt(), ..Default::default() };
            for d in m.get("definitions").lista() {
                s.defs.push((d.get("definition").txt(), d.get("example").txt()));
                for x in d.get("synonyms").lista() {
                    s.sin.push(x.txt());
                }
                for x in d.get("antonyms").lista() {
                    s.ant.push(x.txt());
                }
            }
            for x in m.get("synonyms").lista() {
                s.sin.push(x.txt());
            }
            for x in m.get("antonyms").lista() {
                s.ant.push(x.txt());
            }
            let mut vistos = std::collections::HashSet::new();
            s.sin.retain(|x| vistos.insert(x.to_lowercase()));
            let mut vistos = std::collections::HashSet::new();
            s.ant.retain(|x| vistos.insert(x.to_lowercase()));
            // a mesma classe em dois blocos do Wiktionary vira um só, como no verbete do Mac
            if let Some(o) = v.sentidos.iter_mut().find(|o| o.classe == s.classe) {
                o.defs.extend(s.defs);
                for x in s.sin {
                    if !o.sin.contains(&x) {
                        o.sin.push(x);
                    }
                }
                for x in s.ant {
                    if !o.ant.contains(&x) {
                        o.ant.push(x);
                    }
                }
            } else {
                v.sentidos.push(s);
            }
        }
    }
}
const AGENTE: &str = "WacOS-Dictionary/1.0";
fn buscar_rede(palavra: &str) -> Verbete {
    let mut v = Verbete { palavra: palavra.to_string(), ..Default::default() };
    let q = comum::rede::url_encode(&palavra.to_lowercase());
    let d = comum::rede::get("api.dictionaryapi.dev", &format!("/api/v2/entries/en/{q}"), AGENTE, 2_000_000);
    match &d {
        Some(b) => ler_dicionario(b, &mut v),
        None => v.rede_falhou = true,
    }
    let titulo = comum::rede::url_encode(&palavra.replace(' ', "_"));
    if let Some(b) = comum::rede::get("en.wikipedia.org", &format!("/api/rest_v1/page/summary/{titulo}?redirect=true"), AGENTE, 1_000_000) {
        if let Some(j) = json(&b) {
            // páginas de desambiguação não têm resumo útil
            if j.get("type").txt() != "disambiguation" {
                v.wiki = j.get("extract").txt();
                v.wiki_titulo = j.get("title").txt();
            }
        }
        v.rede_falhou = false;
    }
    if v.palavra.is_empty() {
        v.palavra = palavra.to_string();
    }
    v
}

// ---- cache em disco (uma linha por verbete)
fn caminho_cache() -> std::path::PathBuf {
    data_path("dicionario-cache.txt")
}
fn serializar(v: &Verbete) -> String {
    let mut c = vec![esc(&v.palavra), esc(&v.fonetica), esc(&v.origem), esc(&v.wiki_titulo), esc(&v.wiki)];
    for s in &v.sentidos {
        let defs: Vec<String> = s.defs.iter().map(|(d, e)| format!("{}\u{1}{}", d, e)).collect();
        c.push(esc(&format!("{}\u{2}{}\u{2}{}\u{2}{}", s.classe, defs.join("\u{3}"), s.sin.join("\u{3}"), s.ant.join("\u{3}"))));
    }
    c.join("\t")
}
fn desserializar(l: &str) -> Option<Verbete> {
    let f = split(l);
    if f.len() < 5 {
        return None;
    }
    let mut v = Verbete { palavra: unesc(&f[0]), fonetica: unesc(&f[1]), origem: unesc(&f[2]), wiki_titulo: unesc(&f[3]), wiki: unesc(&f[4]), ..Default::default() };
    for c in &f[5..] {
        let c = unesc(c);
        let p: Vec<&str> = c.split('\u{2}').collect();
        if p.len() < 4 {
            continue;
        }
        let lista = |s: &str| -> Vec<String> { s.split('\u{3}').filter(|x| !x.is_empty()).map(str::to_string).collect() };
        let defs = p[1].split('\u{3}').filter(|x| !x.is_empty()).map(|d| {
            let (a, b) = d.split_once('\u{1}').unwrap_or((d, ""));
            (a.to_string(), b.to_string())
        });
        v.sentidos.push(Sentido { classe: p[0].to_string(), defs: defs.collect(), sin: lista(p[2]), ant: lista(p[3]) });
    }
    Some(v)
}
static CACHE: Mutex<Option<HashMap<String, Verbete>>> = Mutex::new(None);
fn cache_get(p: &str) -> Option<Verbete> {
    let mut g = CACHE.lock().unwrap();
    if g.is_none() {
        let mut m = HashMap::new();
        for l in read_lines(&caminho_cache()) {
            if let Some(v) = desserializar(&l) {
                m.insert(v.palavra.to_lowercase(), v);
            }
        }
        *g = Some(m);
    }
    g.as_ref().unwrap().get(&p.to_lowercase()).cloned()
}
fn cache_put(chave: &str, v: &Verbete) {
    let mut g = CACHE.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    m.insert(chave.to_lowercase(), v.clone());
    if v.palavra.to_lowercase() != chave.to_lowercase() {
        m.insert(v.palavra.to_lowercase(), v.clone());
    }
    // o arquivo guarda até 400 verbetes
    let linhas: Vec<String> = m.values().take(400).map(serializar).collect();
    let _ = write_lines(&caminho_cache(), &linhas);
}

// ---- estado
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fonte {
    Tudo,
    Dicionario,
    Tesauro,
    Wiki,
}
const FONTES: [(Fonte, &str, &str); 4] = [(Fonte::Tudo, "Tudo", "All"), (Fonte::Dicionario, "Dicionário", "Dictionary"), (Fonte::Tesauro, "Tesauro", "Thesaurus"), (Fonte::Wiki, "Wikipédia", "Wikipedia")];

#[derive(Clone, Copy)]
struct Hit {
    kind: i32,
    arg: i32,
    r: RectF,
}

struct St {
    busca: String,
    atual: Option<Verbete>,
    carregando: bool,
    pedido: u64,
    fonte: Fonte,
    hist: Vec<String>,
    pos: usize,
    recentes: Vec<String>,
    zoom: f32,
    scroll: f32,
    altura: f32,
    hits: Vec<Hit>,
    links: Vec<String>, // palavras clicáveis (sinônimos)
}
static A: Global<Option<St>> = Global::new(None);
fn a() -> &'static mut St {
    A.get().as_mut().unwrap()
}
static RESPOSTAS: Mutex<Vec<(u64, String, Verbete)>> = Mutex::new(Vec::new());

fn leo() -> bool {
    comum::leopard::on()
}
fn hit(kind: i32, arg: i32, r: RectF) {
    a().hits.push(Hit { kind, arg, r });
}

fn procurar(palavra: &str, guardar_hist: bool) {
    let p = palavra.trim().to_string();
    if p.is_empty() {
        a().atual = None;
        a().carregando = false;
        invalidate();
        return;
    }
    if guardar_hist {
        let pos = a().pos;
        a().hist.truncate(pos + 1);
        if a().hist.last().map(|x| !x.eq_ignore_ascii_case(&p)).unwrap_or(true) {
            a().hist.push(p.clone());
        }
        a().pos = a().hist.len() - 1;
    }
    a().busca = p.clone();
    a().scroll = 0.0;
    a().pedido += 1;
    if let Some(v) = cache_get(&p) {
        a().atual = Some(v);
        a().carregando = false;
        lembrar_recente(&p);
        invalidate();
        return;
    }
    a().carregando = true;
    invalidate();
    let id = a().pedido;
    let h = wnd();
    let hv = h.0 as isize;
    std::thread::spawn(move || {
        let v = buscar_rede(&p);
        RESPOSTAS.lock().unwrap().push((id, p, v));
        post(HWND(hv as *mut _), WM_PRONTO, 0, 0);
    });
}
fn lembrar_recente(p: &str) {
    let r = &mut a().recentes;
    r.retain(|x| !x.eq_ignore_ascii_case(p));
    r.insert(0, p.to_string());
    r.truncate(30);
    let _ = write_lines(&data_path("dicionario-recentes.txt"), r);
}

// ---- texto com quebra: altura medida pelo DirectWrite
fn altura(t: &str, f: &IDWriteTextFormat, w: f32) -> f32 {
    unsafe {
        let s = wz(t);
        let n = s.len().saturating_sub(1);
        match dw().CreateTextLayout(&s[..n], f, w.max(1.0), 10000.0) {
            Ok(l) => {
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = l.GetMetrics(&mut m);
                m.height
            }
            Err(_) => 20.0,
        }
    }
}
fn fmt_q(size: f32, peso: DWRITE_FONT_WEIGHT, italico: bool, fam: Option<&str>) -> IDWriteTextFormat {
    let fam_ = fam.map(str::to_string).unwrap_or_else(family);
    unsafe {
        let w_ = wz(&fam_);
        let f = dw()
            .CreateTextFormat(comum::windows::core::PCWSTR(w_.as_ptr()), None, peso, if italico { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL }, DWRITE_FONT_STRETCH_NORMAL, size, comum::windows::core::w!("en-us"))
            .unwrap_or_else(|_| fmt(size));
        let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
        let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        f
    }
}

fn cores() -> (Cor, Cor, Cor, Cor) {
    let d = dark() && !leo();
    let tinta = if d { rgb(235, 235, 240, 1.0) } else { rgb(29, 29, 31, 1.0) };
    let cinza = if d { rgb(152, 152, 157, 1.0) } else { rgb(110, 110, 115, 1.0) };
    let linha = if d { rgb(255, 255, 255, 0.12) } else { rgb(0, 0, 0, 0.12) };
    let fundo = if d { rgb(30, 30, 30, 1.0) } else { rgb(255, 255, 255, 1.0) };
    (tinta, cinza, linha, fundo)
}
fn destaque() -> Cor {
    if leo() { rgb(56, 117, 215, 1.0) } else { kit::destaque() }
}

/// o verbete: devolve a altura usada
fn desenhar_verbete(area: RectF, y0: f32) -> f32 {
    let (tinta, cinza, linha, _) = cores();
    let z = a().zoom;
    let serif = if leo() { Some("Palatino Linotype") } else { None };
    let f_cab = fmt_q(30.0 * z, DWRITE_FONT_WEIGHT_BOLD, false, serif);
    let f_fon = fmt_q(16.0 * z, DWRITE_FONT_WEIGHT_NORMAL, false, Some("Segoe UI"));
    let f_classe = fmt_q(15.0 * z, DWRITE_FONT_WEIGHT_NORMAL, true, serif);
    let f_def = fmt_q(15.0 * z, DWRITE_FONT_WEIGHT_NORMAL, false, serif);
    let f_ex = fmt_q(14.0 * z, DWRITE_FONT_WEIGHT_NORMAL, true, serif);
    let f_num = fmt_q(15.0 * z, DWRITE_FONT_WEIGHT_BOLD, false, serif);
    let f_sec = fmt_q(11.0 * z, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, None);
    let f_link = fmt_q(15.0 * z, DWRITE_FONT_WEIGHT_NORMAL, false, serif);
    let x = area.left + 36.0;
    let xr = area.right - 36.0;
    let w = xr - x;
    let mut y = y0 + 24.0;
    let Some(v) = a().atual.clone() else { return 0.0 };
    let fonte = a().fonte;
    let secao = |y: &mut f32, nome: &str| {
        text(&nome.to_uppercase(), &f_sec, rf(x, *y, xr, *y + 16.0 * z), cinza);
        *y += 18.0 * z;
        fill(rf(x, *y, xr, *y + 0.5), linha, 0.0);
        *y += 12.0;
    };
    let mostrar_dic = matches!(fonte, Fonte::Tudo | Fonte::Dicionario) && v.tem_dicionario();
    let mostrar_tes = matches!(fonte, Fonte::Tudo | Fonte::Tesauro) && v.tem_tesauro();
    let mostrar_wiki = matches!(fonte, Fonte::Tudo | Fonte::Wiki) && v.tem_wiki();
    if !mostrar_dic && !mostrar_tes && !mostrar_wiki {
        let msg = if v.rede_falhou {
            tr_pick("Sem conexão com a Internet. O Dicionário precisa da rede para palavras novas.", "No Internet connection. Dictionary needs the network to look up new words.")
        } else {
            tr_pick("Nenhum resultado em", "No entries found in").to_string() + " " + &tr_pick(FONTES.iter().find(|f| f.0 == fonte).unwrap().1, FONTES.iter().find(|f| f.0 == fonte).unwrap().2)
        };
        let f = fmt_wa(15.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
        text(&msg, &f, rf(area.left + 20.0, y0 + 80.0, area.right - 20.0, y0 + 140.0), cinza);
        return 200.0;
    }
    if mostrar_dic {
        if fonte == Fonte::Tudo {
            secao(&mut y, &tr_pick("Dicionário", "Dictionary"));
        }
        let hh = altura(&v.palavra, &f_cab, w);
        text(&v.palavra, &f_cab, rf(x, y, xr, y + hh + 4.0), tinta);
        y += hh + 2.0;
        if !v.fonetica.is_empty() {
            let t = format!("| {} |", v.fonetica.trim_matches('/'));
            text(&t, &f_fon, rf(x, y, xr, y + 24.0 * z), cinza);
            y += 26.0 * z;
        }
        y += 8.0;
        for s in &v.sentidos {
            let ch = altura(&s.classe, &f_classe, w);
            text(&s.classe, &f_classe, rf(x, y, xr, y + ch + 2.0), tinta);
            y += ch + 6.0;
            for (k, (d, ex)) in s.defs.iter().enumerate() {
                let n = (k + 1).to_string();
                let ind = 26.0 * z;
                if s.defs.len() > 1 {
                    text(&n, &f_num, rf(x, y, x + ind, y + 22.0 * z), tinta);
                }
                let dh = altura(d, &f_def, w - ind);
                text(d, &f_def, rf(x + ind, y, xr, y + dh + 2.0), tinta);
                y += dh + 2.0;
                if !ex.is_empty() {
                    let e = format!("“{ex}”");
                    let eh = altura(&e, &f_ex, w - ind);
                    text(&e, &f_ex, rf(x + ind, y, xr, y + eh + 2.0), cinza);
                    y += eh + 2.0;
                }
                y += 8.0;
            }
            y += 8.0;
        }
        if !v.origem.is_empty() {
            text("ORIGIN", &f_sec, rf(x, y, xr, y + 16.0), cinza);
            y += 18.0;
            let oh = altura(&v.origem, &f_def, w);
            text(&v.origem, &f_def, rf(x, y, xr, y + oh + 2.0), tinta);
            y += oh + 10.0;
        }
        y += 14.0;
    }
    if mostrar_tes {
        if fonte == Fonte::Tudo {
            secao(&mut y, &tr_pick("Tesauro", "Thesaurus"));
        } else {
            let hh = altura(&v.palavra, &f_cab, w);
            text(&v.palavra, &f_cab, rf(x, y, xr, y + hh + 4.0), tinta);
            y += hh + 10.0;
        }
        for s in v.sentidos.iter().filter(|s| !s.sin.is_empty() || !s.ant.is_empty()) {
            text(&s.classe, &f_classe, rf(x, y, xr, y + 22.0 * z), tinta);
            y += 24.0 * z;
            for (rot, lista) in [("", &s.sin), ("ANTONYMS", &s.ant)] {
                if lista.is_empty() {
                    continue;
                }
                if !rot.is_empty() {
                    text(rot, &f_sec, rf(x, y + 2.0, xr, y + 18.0), cinza);
                    y += 20.0;
                }
                // as palavras em linha, cada uma clicável (abre o verbete dela)
                let mut cx = x;
                let lh = 22.0 * z;
                for (k, p) in lista.iter().enumerate() {
                    let rotulo = if k + 1 < lista.len() { format!("{p},") } else { p.clone() };
                    let pw = text_w(&f_link, &rotulo) + 6.0;
                    if cx + pw > xr && cx > x {
                        cx = x;
                        y += lh;
                    }
                    let r = rf(cx, y, cx + pw, y + lh);
                    text(&rotulo, &f_link, r, destaque());
                    let idx = a().links.len() as i32;
                    a().links.push(p.clone());
                    hit(20, idx, rf(r.left, r.top, r.left + text_w(&f_link, p), r.bottom));
                    cx += pw;
                }
                y += lh + 8.0;
            }
            y += 6.0;
        }
        y += 14.0;
    }
    if mostrar_wiki {
        if fonte == Fonte::Tudo {
            secao(&mut y, &tr_pick("Wikipédia", "Wikipedia"));
        }
        let t = if v.wiki_titulo.is_empty() { v.palavra.clone() } else { v.wiki_titulo.clone() };
        let f_wt = fmt_q(24.0 * z, DWRITE_FONT_WEIGHT_NORMAL, false, Some(if leo() { "Palatino Linotype" } else { "Georgia" }));
        let th = altura(&t, &f_wt, w);
        text(&t, &f_wt, rf(x, y, xr, y + th + 2.0), tinta);
        y += th + 4.0;
        fill(rf(x, y, xr, y + 0.5), linha, 0.0);
        y += 10.0;
        let wh = altura(&v.wiki, &f_def, w);
        text(&v.wiki, &f_def, rf(x, y, xr, y + wh + 2.0), tinta);
        y += wh + 10.0;
        let lr = rf(x, y, x + 260.0, y + 20.0);
        text(&tr_pick("Ver mais na Wikipédia", "Read more on Wikipedia"), &fmt_q(13.0 * z, DWRITE_FONT_WEIGHT_NORMAL, false, None), lr, destaque());
        hit(21, 0, lr);
        y += 30.0;
    }
    y - y0
}

fn desenhar_conteudo(area: RectF) {
    let (_, cinza, _, fundo) = cores();
    fill(area, fundo, 0.0);
    a().links.clear();
    push_clip(area);
    if a().carregando {
        let f = fmt_wa(14.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
        if comum::liquido::ligado() && !leo() {
            kit::girador(pt((area.left + area.right) / 2.0, area.top + 90.0), 14.0);
        }
        text(&tr_pick("Buscando…", "Searching…"), &f, rf(area.left, area.top + 110.0, area.right, area.top + 140.0), cinza);
    } else if a().atual.is_some() {
        a().altura = desenhar_verbete(area, area.top - a().scroll);
    } else {
        // a tela de abertura, como no Mac: o nome das fontes e uma dica
        let f = fmt_wa(15.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
        let cy = (area.top + area.bottom) / 2.0;
        text(&tr_pick("Digite uma palavra para procurar", "Type a word to look up"), &f, rf(area.left, cy - 30.0, area.right, cy), cinza);
        let f2 = fmt_wa(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
        text(&tr_pick("Dicionário de inglês (Wiktionary) e Wikipédia", "English dictionary (Wiktionary) and Wikipedia"), &f2, rf(area.left, cy, area.right, cy + 22.0), cinza);
    }
    pop_clip();
}

fn desenhar_lateral(r: RectF) {
    let (tinta, cinza, linha, _) = cores();
    let leo = leo();
    if leo {
        fill(r, comum::leopard::sidebar(true, false), 0.0); // o Leopard não tinha modo escuro: o conteúdo fica claro
    } else {
        fill(r, sidebar_color(), 0.0);
    }
    fill(rf(r.right - 0.5, r.top, r.right, r.bottom), linha, 0.0);
    let f = fmt_wa(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    let fp = fmt_wa(11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING);
    let mut y = r.top + 10.0;
    // as fontes em que a palavra atual foi achada, como a lista do Mac
    if let Some(v) = a().atual.clone() {
        if !a().carregando && !v.vazio() {
            for (k, (fo, pt_, en)) in FONTES.iter().enumerate().skip(1) {
                let tem = match fo {
                    Fonte::Dicionario => v.tem_dicionario(),
                    Fonte::Tesauro => v.tem_tesauro(),
                    Fonte::Wiki => v.tem_wiki(),
                    Fonte::Tudo => false,
                };
                if !tem {
                    continue;
                }
                text(&tr_pick(pt_, en).to_uppercase(), &fp, rf(r.left + 16.0, y, r.right - 8.0, y + 18.0), cinza);
                y += 20.0;
                let rr_ = rf(r.left + 8.0, y, r.right - 8.0, y + 24.0);
                let sel = a().fonte == *fo || a().fonte == Fonte::Tudo;
                if sel && a().fonte != Fonte::Tudo {
                    fill(rr_, destaque(), if leo { 0.0 } else { 6.0 });
                }
                let t = if *fo == Fonte::Wiki && !v.wiki_titulo.is_empty() { v.wiki_titulo.clone() } else { v.palavra.clone() };
                text(&t, &f, rf(rr_.left + 10.0, rr_.top, rr_.right - 6.0, rr_.bottom), if sel && a().fonte != Fonte::Tudo { rgb(255, 255, 255, 1.0) } else { tinta });
                hit(2, k as i32, rr_);
                y += 30.0;
            }
            y += 8.0;
        }
    }
    if !a().recentes.is_empty() {
        text(&tr_pick("RECENTES", "RECENT"), &fp, rf(r.left + 16.0, y, r.right - 8.0, y + 18.0), cinza);
        y += 20.0;
        for (k, p) in a().recentes.clone().iter().enumerate() {
            if y > r.bottom - 24.0 {
                break;
            }
            let rr_ = rf(r.left + 8.0, y, r.right - 8.0, y + 24.0);
            text(p, &f, rf(rr_.left + 10.0, rr_.top, rr_.right - 6.0, rr_.bottom), tinta);
            hit(3, k as i32, rr_);
            y += 24.0;
        }
    }
}

fn barra_moderna() {
    let sz = size();
    let dark = dark();
    let vidro = bar() > 0.0;
    let (tinta, cinza, linha, _) = cores();
    if !vidro {
        fill(rf(0.0, 0.0, sz.width, BARRA), if dark { rgb(44, 44, 46, 1.0) } else { rgb(246, 246, 246, 1.0) }, 0.0);
        fill(rf(0.0, BARRA - 0.5, sz.width, BARRA), linha, 0.0);
    }
    let ic = fmt_full(14.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false, Some(&icon_family()));
    // com a barra unificada os botões da janela ficam na faixa da esquerda; sem ela a barra é só nossa
    let x0 = if vidro { comum::semaforo::faixa_esq() + 8.0 } else { 14.0 };
    // voltar | avançar: um grupo só, como no Mac
    let grupo = rf(x0, 10.0, x0 + 72.0, 42.0);
    if vidro {
        glass_button_radius(grupo, dark, false, 16.0);
    }
    bar_button(grupo);
    let pode_v = a().pos > 0;
    let pode_a = a().pos + 1 < a().hist.len();
    text("\u{E76B}", &ic, rf(grupo.left, grupo.top, grupo.left + 36.0, grupo.bottom), if pode_v { tinta } else { cinza });
    text("\u{E76C}", &ic, rf(grupo.left + 36.0, grupo.top, grupo.right, grupo.bottom), if pode_a { tinta } else { cinza });
    hit(10, 0, rf(grupo.left, grupo.top, grupo.left + 36.0, grupo.bottom));
    hit(11, 0, rf(grupo.left + 36.0, grupo.top, grupo.right, grupo.bottom));
    // A- A+
    let g2 = rf(grupo.right + 10.0, 10.0, grupo.right + 82.0, 42.0);
    if vidro {
        glass_button_radius(g2, dark, false, 16.0);
    }
    bar_button(g2);
    text("A", &fmt_wa(11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER), rf(g2.left, g2.top, g2.left + 36.0, g2.bottom), tinta);
    text("A", &fmt_wa(16.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER), rf(g2.left + 36.0, g2.top, g2.right, g2.bottom), tinta);
    hit(12, 0, rf(g2.left, g2.top, g2.left + 36.0, g2.bottom));
    hit(13, 0, rf(g2.left + 36.0, g2.top, g2.right, g2.bottom));
    // as fontes: segmentos no meio
    let d = if vidro && comum::semaforo::direita() { 84.0 } else { 0.0 };
    let sr = rf(sz.width - 14.0 - d - 200.0, 10.0, sz.width - 14.0 - d, 42.0);
    // folga larga dos dois lados: no Tahoe o vidro líquido junta as formas que ficam perto demais
    let (ini, fim) = (g2.right + 36.0, sr.left - 36.0);
    let segw = (fim - ini).min(340.0);
    if segw > 200.0 {
        let cx = (ini + fim) / 2.0;
        let r = rf(cx - segw / 2.0, 12.0, cx + segw / 2.0, 40.0);
        let nomes: Vec<String> = FONTES.iter().map(|f| tr_pick(f.1, f.2)).collect();
        let refs: Vec<&str> = nomes.iter().map(|s| s.as_str()).collect();
        let sel = FONTES.iter().position(|f| f.0 == a().fonte).unwrap_or(0);
        for (k, r) in kit::segmentos(3, r, &refs, sel).iter().enumerate() {
            hit(1, k as i32, *r);
            bar_button(*r);
        }
    }
    glass_field(sr, dark);
    icon_search(pt(sr.left + 18.0, 26.0), cinza, 0.9);
    if app2d::s().field.h.0.is_null() {
        let f = fmt_wa(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
        let q = a().busca.clone();
        text(if q.is_empty() { "" } else { &q }, &f, rf(sr.left + 32.0, sr.top, sr.right - 8.0, sr.bottom), tinta);
        if q.is_empty() {
            text(&tr_pick("Buscar", "Search"), &f, rf(sr.left + 32.0, sr.top, sr.right - 8.0, sr.bottom), cinza);
        }
    }
    hit(4, 0, sr);
    bar_button(sr);
}

fn barra_leopard() {
    let sz = size();
    let dark = dark();
    unsafe { comum::leopard::metal(app2d::rt(), rf(0.0, 0.0, sz.width, BARRA + ABAS), true, dark, true, 0.0) };
    let f_tit = fmt_wa(11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
    text(&tr_pick("Dicionário", "Dictionary"), &f_tit, rf(0.0, 0.0, sz.width, 14.0), rgb(40, 40, 40, 1.0));
    let ic = fmt_full(11.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, false, Some(&icon_family()));
    // o par de botões de metal arredondados do 10.5
    let botao = |r: RectF| {
        unsafe {
            if let Some(lb) = linear(app2d::rt(), &[(0.0, rgb(252, 252, 252, 1.0)), (0.5, rgb(232, 232, 232, 1.0)), (0.51, rgb(220, 220, 220, 1.0)), (1.0, rgb(240, 240, 240, 1.0))], pt(0.0, r.top), pt(0.0, r.bottom)) {
                app2d::rt().FillRoundedRectangle(&comum::rr(r, 4.0, 4.0), &lb);
            }
        }
        stroke_rect(r, rgb(0, 0, 0, 0.45), 4.0, 1.0);
    };
    let g = rf(12.0, 18.0, 68.0, 40.0);
    botao(g);
    fill(rf(40.0, 19.0, 40.5, 39.0), rgb(0, 0, 0, 0.35), 0.0);
    let pode_v = a().pos > 0;
    let pode_a = a().pos + 1 < a().hist.len();
    text("\u{E76B}", &ic, rf(g.left, g.top, 40.0, g.bottom), rgb(40, 40, 40, if pode_v { 1.0 } else { 0.35 }));
    text("\u{E76C}", &ic, rf(40.0, g.top, g.right, g.bottom), rgb(40, 40, 40, if pode_a { 1.0 } else { 0.35 }));
    hit(10, 0, rf(g.left, g.top, 40.0, g.bottom));
    hit(11, 0, rf(40.0, g.top, g.right, g.bottom));
    let g2 = rf(78.0, 18.0, 134.0, 40.0);
    botao(g2);
    fill(rf(106.0, 19.0, 106.5, 39.0), rgb(0, 0, 0, 0.35), 0.0);
    text("A", &fmt_wa(10.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER), rf(g2.left, g2.top, 106.0, g2.bottom), rgb(30, 30, 30, 1.0));
    text("A", &fmt_wa(14.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER), rf(106.0, g2.top, g2.right, g2.bottom), rgb(30, 30, 30, 1.0));
    hit(12, 0, rf(g2.left, g2.top, 106.0, g2.bottom));
    hit(13, 0, rf(106.0, g2.top, g2.right, g2.bottom));
    // a busca redonda
    let sr = rf(sz.width - 230.0, 17.0, sz.width - 14.0, 41.0);
    fill(sr, rgb(255, 255, 255, 1.0), 12.0);
    stroke_rect(sr, rgb(0, 0, 0, 0.45), 12.0, 1.0);
    icon_search(pt(sr.left + 14.0, 29.0), rgb(90, 90, 90, 1.0), 0.8);
    if app2d::s().field.h.0.is_null() {
        let q = a().busca.clone();
        text(if q.is_empty() { "" } else { &q }, &fmt_wa(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING), rf(sr.left + 26.0, sr.top, sr.right - 8.0, sr.bottom), rgb(0, 0, 0, 1.0));
    }
    hit(4, 0, sr);
    // as abas das fontes, centradas embaixo da barra (o texto gravado no metal; a escolhida num fundo escuro)
    let f = fmt_wa(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
    let nomes: Vec<String> = FONTES.iter().map(|x| tr_pick(x.1, x.2)).collect();
    let ws: Vec<f32> = nomes.iter().map(|n| text_w(&f, n) + 24.0).collect();
    let total: f32 = ws.iter().sum();
    let mut x = (sz.width - total) / 2.0;
    let y = BARRA + 3.0;
    for (k, n) in nomes.iter().enumerate() {
        let r = rf(x, y, x + ws[k], y + 22.0);
        let sel = FONTES[k].0 == a().fonte;
        if sel {
            fill(r, rgb(0, 0, 0, 0.32), 11.0);
        }
        text(n, &f, r, if sel { rgb(255, 255, 255, 1.0) } else { rgb(30, 30, 30, 1.0) });
        hit(1, k as i32, r);
        x += ws[k];
    }
    fill(rf(0.0, BARRA + ABAS - 1.0, sz.width, BARRA + ABAS), rgb(0, 0, 0, 0.45), 0.0);
}

fn paint() {
    if !begin_paint() {
        return;
    }
    a().hits.clear();
    let sz = size();
    let (_, _, _, fundo) = cores();
    clear(fundo);
    let top = if leo() { BARRA + ABAS } else { BARRA };
    let sbw = if sz.width > 640.0 { SB } else { 0.0 };
    if sbw > 0.0 {
        desenhar_lateral(rf(0.0, top, sbw, sz.height));
    }
    desenhar_conteudo(rf(sbw, top, sz.width, sz.height));
    if leo() {
        barra_leopard();
    } else {
        barra_moderna();
    }
    end_paint();
}

fn abrir_busca() {
    let Some(ht) = a().hits.iter().find(|x| x.kind == 4).copied() else { return };
    let r = ht.r;
    let ins = if leo() { 26.0 } else { 32.0 };
    let q = a().busca.clone();
    field_open(rf(r.left + ins, r.top + 3.0, r.right - 8.0, r.bottom - 3.0), &q, if leo() { 12.0 } else { 13.0 }, false, |t, key| {
        unsafe {
            let _ = KillTimer(wnd(), T_DIGITAR);
        }
        if key == VK_RETURN.0 as i32 {
            procurar(&t, true);
        } else if key == VK_ESCAPE.0 as i32 {
            invalidate();
        } else {
            a().busca = t;
            invalidate();
        }
    });
}
fn texto_campo() -> Option<String> {
    let fh = app2d::s().field.h;
    if fh.0.is_null() {
        return None;
    }
    unsafe {
        let n = GetWindowTextLengthW(fh);
        let mut buf = vec![0u16; n as usize + 1];
        let got = GetWindowTextW(fh, &mut buf);
        Some(String::from_utf16_lossy(&buf[..got as usize]))
    }
}
fn mudar_zoom(d: f32) {
    a().zoom = (a().zoom + d).clamp(0.7, 2.0);
    set_app_setting("dicionario_zoom", &format!("{:.1}", a().zoom));
    invalidate();
}
fn ir(d: i32) {
    let np = a().pos as i32 + d;
    if np < 0 || np as usize >= a().hist.len() {
        return;
    }
    a().pos = np as usize;
    let p = a().hist[a().pos].clone();
    procurar(&p, false);
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let s_ = sc();
        match m {
            WM_PAINT => return wm_paint(h, paint),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => on_size(l),
            WM_DPICHANGED => on_dpi(w_, l),
            WM_SETTINGCHANGE => invalidate(),
            m_ if m_ == WM_APP + 77 => field_close(),
            WM_PRONTO => {
                let lista: Vec<_> = std::mem::take(&mut *RESPOSTAS.lock().unwrap());
                for (id, chave, v) in lista {
                    if !v.vazio() {
                        cache_put(&chave, &v);
                        lembrar_recente(&v.palavra);
                    }
                    if id == a().pedido {
                        a().atual = Some(v);
                        a().carregando = false;
                    }
                }
                invalidate();
            }
            WM_CTLCOLOREDIT => {
                let bg = if leo() { colorref(255, 255, 255) } else if dark() { colorref(58, 58, 60) } else { colorref(228, 228, 233) };
                return field_colors(comum::windows::Win32::Graphics::Gdi::HDC(w_.0 as *mut _), bg);
            }
            WM_COMMAND if hiword(w_.0) == 0x0300 => {
                // busca enquanto digita: 350 ms depois da última tecla
                SetTimer(h, T_DIGITAR, 350, None);
            }
            WM_TIMER if w_.0 == T_DIGITAR => {
                let _ = KillTimer(h, T_DIGITAR);
                if let Some(t) = texto_campo() {
                    if !t.trim().is_empty() && !t.trim().eq_ignore_ascii_case(&a().busca) {
                        procurar(&t, true);
                    }
                }
            }
            WM_MOUSEWHEEL => {
                if GetKeyState(VK_CONTROL.0 as i32) < 0 {
                    mudar_zoom(if wheel_delta(w_) > 0.0 { 0.1 } else { -0.1 });
                } else {
                    let vis = size().height - BARRA;
                    let mx = (a().altura - vis + 40.0).max(0.0);
                    a().scroll = (a().scroll - wheel_delta(w_) / 120.0 * 60.0).clamp(0.0, mx);
                    invalidate();
                }
            }
            WM_LBUTTONDOWN | WM_RBUTTONUP => {
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                let ht = a().hits.iter().rev().find(|ht| in_rect(&ht.r, x, y)).copied();
                if ht.map(|x| x.kind) != Some(4) && !app2d::s().field.h.0.is_null() {
                    field_close();
                }
                let Some(ht) = ht else { return LRESULT(0) };
                if m == WM_RBUTTONUP {
                    if ht.kind == 3 {
                        let p = to_screen(h, get_x_lparam(l), get_y_lparam(l));
                        let items = [Item::new(tr_pick("Procurar", "Look Up"), 1), Item::new(tr_pick("Limpar Recentes", "Clear Recents"), 2)];
                        match ctxmenu::show_items(h, p, &items) {
                            1 => {
                                let w = a().recentes[ht.arg as usize].clone();
                                procurar(&w, true);
                            }
                            2 => {
                                a().recentes.clear();
                                let _ = write_lines(&data_path("dicionario-recentes.txt"), &[]);
                            }
                            _ => {}
                        }
                        invalidate();
                    }
                    return LRESULT(0);
                }
                match ht.kind {
                    1 => {
                        a().fonte = FONTES[ht.arg as usize].0;
                        a().scroll = 0.0;
                    }
                    2 => {
                        a().fonte = FONTES[ht.arg as usize].0;
                        a().scroll = 0.0;
                    }
                    3 => {
                        let w = a().recentes[ht.arg as usize].clone();
                        procurar(&w, true);
                    }
                    4 => {
                        abrir_busca();
                        return LRESULT(0);
                    }
                    10 => ir(-1),
                    11 => ir(1),
                    12 => mudar_zoom(-0.1),
                    13 => mudar_zoom(0.1),
                    20 => {
                        if let Some(p) = a().links.get(ht.arg as usize).cloned() {
                            procurar(&p, true);
                        }
                    }
                    21 => {
                        if let Some(v) = &a().atual {
                            let t = if v.wiki_titulo.is_empty() { &v.palavra } else { &v.wiki_titulo };
                            let _ = shell_open(&format!("https://en.wikipedia.org/wiki/{}", comum::rede::url_encode(&t.replace(' ', "_"))), None);
                        }
                    }
                    _ => {}
                }
                invalidate();
            }
            WM_KEYDOWN => {
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let alt = GetKeyState(VK_MENU.0 as i32) < 0;
                match VIRTUAL_KEY(w_.0 as u16) {
                    VK_LEFT if alt => ir(-1),
                    VK_RIGHT if alt => ir(1),
                    VK_BROWSER_BACK => ir(-1),
                    VK_BROWSER_FORWARD => ir(1),
                    VK_OEM_PLUS | VK_ADD if ctrl => mudar_zoom(0.1),
                    VK_OEM_MINUS | VK_SUBTRACT if ctrl => mudar_zoom(-0.1),
                    k if ctrl && (k.0 as u8 == b'F' || k.0 as u8 == b'L') => abrir_busca(),
                    k if ctrl && (b'1'..=b'4').contains(&(k.0 as u8)) => {
                        a().fonte = FONTES[(k.0 as u8 - b'1') as usize].0;
                        invalidate();
                    }
                    _ => {}
                }
            }
            WM_CHAR => {
                // digitar com a janela em foco já vai para a busca, como no Mac
                let c = w_.0 as u32;
                if c >= 32 && app2d::s().field.h.0.is_null() && GetKeyState(VK_CONTROL.0 as i32) >= 0 {
                    a().busca.clear();
                    abrir_busca();
                    let fh = app2d::s().field.h;
                    if !fh.0.is_null() {
                        let _ = PostMessageW(fh, WM_CHAR, w_, l);
                    }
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
    *A.get() = Some(St {
        busca: String::new(),
        atual: None,
        carregando: false,
        pedido: 0,
        fonte: Fonte::Tudo,
        hist: Vec::new(),
        pos: 0,
        recentes: read_lines(&data_path("dicionario-recentes.txt")).into_iter().filter(|x| !x.trim().is_empty()).take(30).collect(),
        zoom: comum::ajustes::setting("dicionario_zoom", "1.0").parse().unwrap_or(1.0f32).clamp(0.7, 2.0),
        scroll: 0.0,
        altura: 0.0,
        hits: Vec::new(),
        links: Vec::new(),
    });
    set_bar_wanted(BARRA);
    let Some(h) = create_main("DicionarioJanela", &tr_pick("Dicionário", "Dictionary"), proc_, 900, 640) else { std::process::exit(1) };
    // dictionary:// e "WacOSDictionary palavra": abre já no verbete (o Spotlight e o menu "Procurar" usam isso)
    let args: Vec<String> = std::env::args().skip(1).collect();
    let com_valor = ["--estilo", "--foto", "--foto-espera", "--palavra"];
    let arg = args.iter().enumerate().find(|(i, x)| !x.starts_with("--") && (*i == 0 || !com_valor.contains(&args[i - 1].as_str()))).map(|(_, x)| x.clone());
    let palavra = arg_valor("--palavra").or(arg.map(|x| x.trim_start_matches("dict://").trim_start_matches("dictionary://").replace("%20", " ")));
    if let Some(p) = palavra {
        procurar(&p, true);
    }
    show(h, SW_SHOWNORMAL);
    std::process::exit(app2d::run());
}
