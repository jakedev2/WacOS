//! O que o Safari guarda em %APPDATA%\Shell\Safari: favoritos, lista de leitura, histórico, ajustes, perfis e o
//! relatório de privacidade. Arquivos de texto com campos separados por tab (como os outros apps do WacOS).

use std::collections::HashMap;
use std::path::PathBuf;

pub fn pasta() -> PathBuf {
    let p = comum::data_path("Safari");
    let _ = std::fs::create_dir_all(&p);
    p
}
/// o que sobrou do bloqueador de anúncios, do Somente HTTPS e do DNS seguro (tirados do Safari): as listas baixadas,
/// os sites de exceção e as linhas dessas opções no ajustes.txt
pub fn limpar_restos_antigos() {
    if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        let _ = std::fs::remove_dir_all(PathBuf::from(base).join("WacOS").join("Safari").join("Listas"));
    }
    let raiz = pasta();
    let _ = std::fs::remove_file(raiz.join("bloqueador_excecoes.txt"));
    if let Ok(rd) = std::fs::read_dir(raiz.join("perfis")) {
        for e in rd.flatten() {
            let _ = std::fs::remove_file(e.path().join("bloqueador_excecoes.txt"));
        }
    }
    // o bloqueio de rastreadores passou a vir desligado (pedido do usuário): quem tinha o 1 gravado pelo padrão antigo
    // fica desligado uma vez; ligar de novo depois vale (a marca impede de repetir)
    let marca = raiz.join("rastreio_padrao_desligado.txt");
    if !marca.exists() {
        let mut aj = ajustes();
        if aj.bloquear_rastreadores {
            aj.bloquear_rastreadores = false;
            salvar_ajustes(&aj);
        }
        let _ = std::fs::write(&marca, "1");
    }
    let txt = std::fs::read_to_string(raiz.join("ajustes.txt")).unwrap_or_default();
    if txt.lines().any(|l| l.starts_with("bloquear_anuncios=") || l.starts_with("so_https=") || l.starts_with("dns=")) {
        salvar_ajustes(&ajustes());
    }
}
/// o perfil em uso: favoritos, histórico, Lista de Leitura, abas fixadas, sessão, privacidade e o vínculo com o
/// Chrome são de cada perfil (o "Personal" fica na raiz, como antes; os outros em perfis\<nome>)
static PERFIL: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
const DO_PERFIL: &[&str] = &["ext_verificado.txt", "grupos.txt", "abas_sem_grupo.txt", "permissoes.txt", "zoom_sites.txt", "leitor_sites.txt", "favoritos.txt", "leitura.txt", "historico.txt", "fixadas.txt", "sessao.txt", "privacidade.txt", "chrome.txt", "extensoes.txt", "extensoes_pendentes.txt", "extensoes_ocultas.txt", "senhas_nunca.txt", "senhas_apagadas.txt", "limpar_pendente.txt", "destaques.txt"];

pub fn usar_perfil(p: &str) {
    *PERFIL.lock().unwrap() = p.to_string();
}
pub fn perfil_atual() -> String {
    PERFIL.lock().unwrap().clone()
}
/// roda `f` com outro perfil (importar para um perfil que não é o desta janela)
pub fn com_perfil<T>(p: &str, f: impl FnOnce() -> T) -> T {
    let antes = perfil_atual();
    usar_perfil(p);
    let r = f();
    usar_perfil(&antes);
    r
}
/// o nome do perfil sem caracteres que não cabem em nome de pasta
pub fn nome_seguro(p: &str) -> String {
    let s: String = p.chars().filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-' || *c == '_').collect();
    let s = s.trim().to_string();
    if s.is_empty() {
        "Perfil".into()
    } else {
        s
    }
}
pub fn pasta_do_perfil() -> PathBuf {
    let p = perfil_atual();
    if p.is_empty() || p == "Personal" {
        pasta()
    } else {
        let d = pasta().join("perfis").join(nome_seguro(&p));
        let _ = std::fs::create_dir_all(&d);
        d
    }
}
fn arq(n: &str) -> PathBuf {
    if DO_PERFIL.contains(&n) {
        pasta_do_perfil().join(n)
    } else {
        pasta().join(n)
    }
}
fn ler(n: &str) -> Vec<String> {
    std::fs::read_to_string(arq(n)).map(|s| s.lines().map(str::to_string).collect()).unwrap_or_default()
}
/// grava inteiro (num .tmp e troca, para não perder o arquivo se cair no meio)
fn gravar(n: &str, linhas: &[String]) {
    let p = arq(n);
    let tmp = p.with_extension("tmp");
    let mut s = linhas.join("\r\n");
    s.push_str("\r\n");
    if std::fs::write(&tmp, s).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}
fn limpa(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}
pub fn agora() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[derive(Clone, Default, Debug)]
pub struct Link {
    pub titulo: String,
    pub url: String,
    pub quando: i64,
    /// favoritos: a pasta ("" = solta); Lista de Leitura: lido e o arquivo da cópia offline
    pub pasta: String,
    pub lido: bool,
    pub offline: String,
}

// ---------------------------------------------------------------- favoritos
pub fn favoritos() -> Vec<Link> {
    let l = ler("favoritos.txt");
    if l.is_empty() && !arq("favoritos.txt").exists() {
        // os de fábrica, como os do Safari (sem marcas de terceiros no desenho: o ícone vem do site)
        let v: Vec<Link> = [
            ("Apple", "https://www.apple.com/"),
            ("Wikipedia", "https://www.wikipedia.org/"),
            ("YouTube", "https://www.youtube.com/"),
            ("GitHub", "https://github.com/renzyxreal/WacOS"),
            ("Google Maps", "https://maps.google.com/"),
            ("News", "https://news.google.com/"),
            ("Weather", "https://weather.com/"),
            ("Reddit", "https://www.reddit.com/"),
        ]
        .iter()
        .map(|(t, u)| Link { titulo: t.to_string(), url: u.to_string(), quando: 0, ..Default::default() })
        .collect();
        salvar_favoritos(&v);
        return v;
    }
    l.iter()
        .filter_map(|x| {
            let mut p = x.split('\t');
            let t = p.next()?.to_string();
            let u = p.next()?.to_string();
            let pasta = p.next().unwrap_or("").to_string();
            (!u.is_empty()).then_some(Link { titulo: t, url: u, quando: 0, pasta, ..Default::default() })
        })
        .collect()
}
pub fn salvar_favoritos(v: &[Link]) {
    gravar("favoritos.txt", &v.iter().map(|l| format!("{}\t{}\t{}", limpa(&l.titulo), limpa(&l.url), limpa(&l.pasta))).collect::<Vec<_>>());
}

// ---------------------------------------------------------------- lista de leitura
pub fn leitura() -> Vec<Link> {
    ler("leitura.txt")
        .iter()
        .filter_map(|x| {
            let mut p = x.split('\t');
            let t = p.next()?.to_string();
            let u = p.next()?.to_string();
            let q = p.next().and_then(|q| q.parse().ok()).unwrap_or(0);
            let lido = p.next() == Some("1");
            let offline = p.next().unwrap_or("").to_string();
            (!u.is_empty()).then_some(Link { titulo: t, url: u, quando: q, lido, offline, ..Default::default() })
        })
        .collect()
}
pub fn salvar_leitura(v: &[Link]) {
    gravar("leitura.txt", &v.iter().map(|l| format!("{}\t{}\t{}\t{}\t{}", limpa(&l.titulo), limpa(&l.url), l.quando, if l.lido { 1 } else { 0 }, limpa(&l.offline))).collect::<Vec<_>>());
}

/// as pastas dos favoritos, na ordem em que aparecem
pub fn pastas(v: &[Link]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in v {
        if !l.pasta.is_empty() && !out.contains(&l.pasta) {
            out.push(l.pasta.clone());
        }
    }
    out
}

/// favoritos em HTML (o formato que Safari, Chrome e Firefox exportam e importam)
pub fn exportar_html(v: &[Link]) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let mut o = String::from("<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n");
    for l in v.iter().filter(|l| l.pasta.is_empty()) {
        o.push_str(&format!("    <DT><A HREF=\"{}\">{}</A>\n", esc(&l.url), esc(&l.titulo)));
    }
    for p in pastas(v) {
        o.push_str(&format!("    <DT><H3>{}</H3>\n    <DL><p>\n", esc(&p)));
        for l in v.iter().filter(|l| l.pasta == p) {
            o.push_str(&format!("        <DT><A HREF=\"{}\">{}</A>\n", esc(&l.url), esc(&l.titulo)));
        }
        o.push_str("    </DL><p>\n");
    }
    o.push_str("</DL><p>\n");
    o
}
/// lê o HTML de favoritos (pastas de 1 nível; as de dentro ficam com o nome da de cima)
pub fn importar_html(s: &str) -> Vec<Link> {
    let des = |s: &str| s.replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&#39;", "'").replace("&amp;", "&");
    let mut v = Vec::new();
    let mut pilha: Vec<String> = Vec::new();
    let mut pendente: Option<String> = None;
    // só ASCII: as posições achadas em `baixo` valem em `s` (to_lowercase muda o tamanho de "İ", "K"... e
    // cortava o texto fora do lugar, até no meio de um caractere)
    let baixo = s.to_ascii_lowercase();
    let mut i = 0;
    while i < s.len() {
        let resto = &baixo[i..];
        if resto.starts_with("<h3") {
            // a < b: um <h3 sem ">" antes do </h3> cortava o texto ao contrário (pânico)
            if let (Some(a), Some(b)) = (resto.find('>'), resto.find("</h3>")) {
                if a < b {
                    pendente = Some(des(s[i + a + 1..i + b].trim()));
                    i += b + 5;
                    continue;
                }
            }
        } else if resto.starts_with("<dl") {
            pilha.push(pendente.take().unwrap_or_default());
        } else if resto.starts_with("</dl") {
            pilha.pop();
        } else if resto.starts_with("<a ") {
            // o href dentro da própria tag e o ">" antes do </a> (senão o corte ia ao contrário e dava pânico)
            let achou = match (resto.find("href=\""), resto.find('>'), resto.find("</a>")) {
                (Some(h), Some(a), Some(b)) if h < a && a < b => Some((h, a, b)),
                _ => None,
            };
            if let Some((h, a, b)) = achou {
                let u0 = i + h + 6;
                let u1 = s[u0..].find('"').map(|k| u0 + k).unwrap_or(u0);
                let url = des(&s[u0..u1]);
                let titulo = des(s[i + a + 1..i + b].trim());
                // a pasta de 1º nível dentro da raiz (pilha[0] = raiz, pilha[1] = barra/pasta)
                let pasta = pilha.iter().skip(1).find(|p| !p.is_empty() && !p.eq_ignore_ascii_case("Favorites Bar") && !p.eq_ignore_ascii_case("Bookmarks Bar") && !p.eq_ignore_ascii_case("Barra de favoritos")).cloned().unwrap_or_default();
                if url.starts_with("http") {
                    v.push(Link { titulo, url, pasta, ..Default::default() });
                }
                i += b + 4;
                continue;
            }
        }
        i += s[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
    }
    v
}

pub fn historico() -> Vec<Link> {
    let mut v: Vec<Link> = ler("historico.txt")
        .iter()
        .filter_map(|x| {
            let mut p = x.splitn(3, '\t');
            let q = p.next()?.parse().ok()?;
            let t = p.next()?.to_string();
            let u = p.next()?.to_string();
            Some(Link { titulo: t, url: u, quando: q, ..Default::default() })
        })
        .collect();
    v.reverse();
    v
}
pub fn anotar_visita(titulo: &str, url: &str) {
    use std::io::Write;
    if url.is_empty() || url.starts_with("about:") || url.starts_with("data:") {
        return;
    }
    let p = arq("historico.txt");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = write!(f, "{}\t{}\t{}\r\n", agora(), limpa(titulo), limpa(url));
    }
    // apara de vez em quando
    if std::fs::metadata(&p).map(|m| m.len() > 1_500_000).unwrap_or(false) {
        let l = ler("historico.txt");
        let n = l.len();
        gravar("historico.txt", &l[n.saturating_sub(5000)..]);
    }
}
/// junta visitas importadas (do Chrome) ao histórico, em ordem de data, sem repetir a mesma visita
pub fn juntar_historico(novos: &[Link]) -> usize {
    let mut todos: Vec<(i64, String, String)> = ler("historico.txt")
        .iter()
        .filter_map(|x| {
            let mut p = x.splitn(3, '\t');
            let q = p.next()?.parse().ok()?;
            Some((q, p.next()?.to_string(), p.next()?.to_string()))
        })
        .collect();
    let mut vistos: std::collections::HashSet<(i64, String)> = todos.iter().map(|x| (x.0, x.2.clone())).collect();
    let mut n = 0;
    for l in novos {
        if l.url.is_empty() || !vistos.insert((l.quando, l.url.clone())) {
            continue;
        }
        todos.push((l.quando, limpa(&l.titulo), limpa(&l.url)));
        n += 1;
    }
    todos.sort_by_key(|x| x.0);
    let k = todos.len().saturating_sub(8000);
    gravar("historico.txt", &todos[k..].iter().map(|x| format!("{}\t{}\t{}", x.0, x.1, x.2)).collect::<Vec<_>>());
    n
}
/// favoritos importados: entram no fim, sem repetir endereço
pub fn juntar_favoritos(novos: &[Link]) -> usize {
    let mut v = favoritos();
    let mut n = 0;
    for l in novos {
        if l.url.is_empty() || v.iter().any(|f| f.url == l.url) {
            continue;
        }
        v.push(l.clone());
        n += 1;
    }
    if n > 0 {
        salvar_favoritos(&v);
    }
    n
}

// ---------------------------------------------------------------- vínculo com o Chrome (sincronização)
#[derive(Clone, Default, Debug)]
pub struct Vinculo {
    /// a pasta do perfil do Chrome ("Default", "Profile 1"...); vazio = sem vínculo
    pub pasta: String,
    pub nome: String,
    pub ultimo: i64,
    pub favoritos: bool,
    pub historico: bool,
    pub extensoes: bool,
}
pub fn vinculo() -> Vinculo {
    let mut v = Vinculo { favoritos: true, historico: true, extensoes: true, ..Default::default() };
    for l in ler("chrome.txt") {
        let Some((k, x)) = l.split_once('=') else { continue };
        match k {
            "pasta" => v.pasta = x.to_string(),
            "nome" => v.nome = x.to_string(),
            "ultimo" => v.ultimo = x.parse().unwrap_or(0),
            "favoritos" => v.favoritos = x == "1",
            "historico" => v.historico = x == "1",
            "extensoes" => v.extensoes = x == "1",
            _ => {}
        }
    }
    v
}
pub fn salvar_vinculo(v: &Vinculo) {
    let b = |x: bool| if x { "1" } else { "0" };
    gravar(
        "chrome.txt",
        &[
            format!("pasta={}", limpa(&v.pasta)),
            format!("nome={}", limpa(&v.nome)),
            format!("ultimo={}", v.ultimo),
            format!("favoritos={}", b(v.favoritos)),
            format!("historico={}", b(v.historico)),
            format!("extensoes={}", b(v.extensoes)),
        ],
    );
}

// ---------------------------------------------------------------- extensões
/// id da extensão no motor -> a pasta dela (o motor não diz onde está; o ícone e o popup vêm do manifest)
pub fn extensoes_pastas() -> Vec<(String, String)> {
    ler("extensoes.txt").iter().filter_map(|l| l.split_once('\t').map(|(a, b)| (a.to_string(), b.to_string()))).collect()
}
pub fn salvar_extensoes_pastas(v: &[(String, String)]) {
    gravar("extensoes.txt", &v.iter().map(|(a, b)| format!("{a}\t{b}")).collect::<Vec<_>>());
}
/// extensões copiadas para um perfil que ainda não abriu (o motor só instala com o perfil aberto)
pub fn extensoes_pendentes() -> Vec<String> {
    ler("extensoes_pendentes.txt").into_iter().filter(|x| !x.trim().is_empty()).collect()
}
pub fn salvar_extensoes_pendentes(v: &[String]) {
    if v.is_empty() {
        let _ = std::fs::remove_file(arq("extensoes_pendentes.txt"));
    } else {
        gravar("extensoes_pendentes.txt", v);
    }
}

/// Ajustes > Geral > "Remover itens do histórico": tira as visitas mais velhas que `dias`
pub fn podar_historico(dias: i64) {
    if dias <= 0 {
        return;
    }
    let limite = agora() - dias * 86400;
    let l = ler("historico.txt");
    let v: Vec<String> = l.iter().filter(|x| x.split('\t').next().and_then(|q| q.parse::<i64>().ok()).is_some_and(|q| q >= limite)).cloned().collect();
    if v.len() != l.len() {
        gravar("historico.txt", &v);
    }
}
/// apaga um site do histórico (todas as visitas do endereço)
pub fn apagar_do_historico(url: &str) {
    let l = ler("historico.txt");
    let v: Vec<String> = l.iter().filter(|x| x.splitn(3, '\t').nth(2) != Some(url)).cloned().collect();
    gravar("historico.txt", &v);
}
/// pasta das cópias offline da Lista de Leitura
pub fn pasta_offline() -> PathBuf {
    let p = pasta_do_perfil().join("offline");
    let _ = std::fs::create_dir_all(&p);
    p
}

pub fn limpar_historico() {
    let _ = std::fs::remove_file(arq("historico.txt"));
    let _ = std::fs::remove_file(arq("privacidade.txt"));
}
/// History > Clear History… com um período: tira as visitas a partir de `desde` (segundos desde 1970)
pub fn limpar_historico_desde(desde: i64) {
    let ficam: Vec<String> = ler("historico.txt").into_iter().filter(|x| x.split('\t').next().and_then(|q| q.parse::<i64>().ok()).is_some_and(|q| q < desde)).collect();
    gravar("historico.txt", &ficam);
}
/// os sites mais visitados (por domínio), para a Página Inicial
pub fn frequentes(h: &[Link], n: usize) -> Vec<Link> {
    let mut cont: HashMap<String, (usize, Link)> = HashMap::new();
    for l in h {
        let d = dominio(&l.url);
        if d.is_empty() {
            continue;
        }
        let e = cont.entry(d).or_insert((0, l.clone()));
        e.0 += 1;
    }
    let mut v: Vec<(usize, Link)> = cont.into_values().collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.quando.cmp(&a.1.quando)));
    v.into_iter().take(n).map(|x| x.1).collect()
}

/// "https://www.exemplo.com/a" -> "exemplo.com"
pub fn dominio(url: &str) -> String {
    let s = url.split("://").nth(1).unwrap_or(url);
    let h = s.split(['/', '?', '#']).next().unwrap_or("");
    let h = h.rsplit('@').next().unwrap_or(h);
    let h = h.split(':').next().unwrap_or(h);
    h.trim_start_matches("www.").to_lowercase()
}

// ---------------------------------------------------------------- ajustes do Safari
#[derive(Clone, Debug)]
pub struct Ajustes {
    /// google | bing | duckduckgo | ecosia | yahoo
    pub motor: String,
    /// separado | compacto
    pub layout: String,
    pub barra_lateral: bool,
    /// Ajustes > Abas > Aparência > Barra lateral: ao lado da página (false, o padrão) ou sobre ela (true, a página
    /// ocupa a largura toda e o vidro da barra mostra a página por baixo)
    pub lateral_sobre: bool,
    /// o botão de Ajustes (engrenagem) na cápsula da direita da barra de ferramentas
    pub botao_ajustes: bool,
    pub cor_na_barra: bool,
    pub sempre_barra_abas: bool,
    pub barra_favoritos: bool,
    pub pagina_inicial: bool,
    pub inicial_frequentes: bool,
    pub inicial_privacidade: bool,
    pub inicial_leitura: bool,
    pub bloquear_rastreadores: bool,
    /// Tradução (traducao.rs): oferecer quando a página está em outro idioma; serviço "" | deepl | microsoft; região
    /// do Microsoft Translator (a chave fica cifrada em traducao.dat)
    pub traduzir_oferecer: bool,
    /// Sincronizar entre computadores (sincronia.rs): a pasta da nuvem ("" = desligado) e as senhas junto
    pub sync_pasta: String,
    pub sync_senhas: bool,
    /// Privacidade: o nível de prevenção de rastreio do motor (basico | equilibrado | estrito) e apagar cookies e dados
    /// dos sites ao fechar
    pub rastreio: String,
    pub limpar_ao_fechar: bool,
    /// Economia de memória: suspender as abas de fundo paradas há N minutos (0 = nunca)
    pub suspender_min: i64,
    /// Picture in Picture automático ao sair de uma aba com vídeo tocando
    pub pip_auto: bool,
    /// Ajustes > Abas > Aparência: o Liquid Glass do Safari (o vidro do rust-glass com as molas). Desligado, o vidro fosco
    /// de antes, mesmo com as Animações líquidas do sistema ligadas. Não mexe nos argumentos do motor
    pub liquid_glass: bool,
    /// quem faz o Resumo da página: auto | claude_code | codex | api | local
    pub resumo_servico: String,
    pub traducao_servico: String,
    pub traducao_regiao: String,
    pub zoom: f64,
    /// nova | sessao (o Safari abre com uma janela nova ou com as janelas da última sessão)
    pub abrir_com: String,
    pub endereco_completo: bool,
    pub sugestoes: bool,
    pub menu_develop: bool,
    /// "" = a pasta Downloads do Windows
    pub pasta_downloads: String,
    pub perguntar_download: bool,
    /// dias que o histórico fica (0 = até apagar à mão)
    pub remover_hist_dias: i64,
    /// Página Inicial: imagem de fundo e "Abas Fechadas Recentemente"
    pub fundo_inicial: String,
    pub inicial_fechadas: bool,
    /// Lista de Leitura: guardar a página para ler offline ao adicionar
    pub leitura_offline: bool,
    /// Leitor: fonte (sistema, newyork, georgia, palatino), tamanho (px) e tema (auto, branco, sepia, cinza, preto)
    pub leitor_fonte: String,
    pub leitor_tam: i32,
    pub leitor_tema: String,
    /// Preenchimento Automático e Segurança
    pub autofill_senhas: bool,
    pub autofill_geral: bool,
    pub aviso_fraude: bool,
    pub javascript: bool,
    pub bloquear_popups: bool,
    /// Página Inicial: mostrar os Favoritos
    pub inicial_favoritos: bool,
    /// janelas e abas novas abrem com: inicio (Página Inicial) | vazia | home (a página inicial escolhida)
    pub abrir_aba: String,
    pub homepage: String,
}
impl Default for Ajustes {
    fn default() -> Self {
        Ajustes {
            motor: "google".into(),
            layout: "separado".into(),
            barra_lateral: false,
            lateral_sobre: false,
            botao_ajustes: true,
            cor_na_barra: true,
            sempre_barra_abas: false,
            barra_favoritos: false,
            pagina_inicial: true,
            inicial_frequentes: true,
            inicial_privacidade: true,
            inicial_leitura: true,
            bloquear_rastreadores: false,
            traduzir_oferecer: true,
            sync_pasta: String::new(),
            sync_senhas: false,
            rastreio: "equilibrado".into(),
            limpar_ao_fechar: false,
            suspender_min: 30,
            pip_auto: true,
            liquid_glass: true,
            resumo_servico: "auto".into(),
            traducao_servico: String::new(),
            traducao_regiao: String::new(),
            zoom: 1.0,
            abrir_com: "nova".into(),
            endereco_completo: false,
            sugestoes: true,
            menu_develop: true,
            pasta_downloads: String::new(),
            perguntar_download: false,
            remover_hist_dias: 365,
            fundo_inicial: String::new(),
            inicial_fechadas: true,
            leitura_offline: true,
            leitor_fonte: "sistema".into(),
            leitor_tam: 20,
            leitor_tema: "auto".into(),
            autofill_senhas: true,
            autofill_geral: true,
            aviso_fraude: false,
            javascript: true,
            bloquear_popups: true,
            inicial_favoritos: true,
            abrir_aba: "inicio".into(),
            homepage: String::new(),
        }
    }
}
pub fn ajustes() -> Ajustes {
    let mut a = Ajustes::default();
    for l in ler("ajustes.txt") {
        let Some((k, v)) = l.split_once('=') else { continue };
        let b = v.trim() == "1";
        match k.trim() {
            "motor" => a.motor = v.trim().into(),
            "layout" => a.layout = v.trim().into(),
            "barra_lateral" => a.barra_lateral = b,
            "lateral_sobre" => a.lateral_sobre = b,
            "botao_ajustes" => a.botao_ajustes = b,
            "cor_na_barra" => a.cor_na_barra = b,
            "sempre_barra_abas" => a.sempre_barra_abas = b,
            "barra_favoritos" => a.barra_favoritos = b,
            "pagina_inicial" => a.pagina_inicial = b,
            "inicial_frequentes" => a.inicial_frequentes = b,
            "inicial_privacidade" => a.inicial_privacidade = b,
            "inicial_leitura" => a.inicial_leitura = b,
            "bloquear_rastreadores" => a.bloquear_rastreadores = b,
            "traduzir_oferecer" => a.traduzir_oferecer = b,
            "sync_pasta" => a.sync_pasta = v.trim().into(),
            "sync_senhas" => a.sync_senhas = b,
            "rastreio" => a.rastreio = v.trim().into(),
            "limpar_ao_fechar" => a.limpar_ao_fechar = b,
            "suspender_min" => a.suspender_min = v.trim().parse().unwrap_or(30),
            "pip_auto" => a.pip_auto = b,
            "liquid_glass" => a.liquid_glass = b,
            "resumo_servico" => a.resumo_servico = v.trim().into(),
            "traducao_servico" => a.traducao_servico = v.trim().into(),
            "traducao_regiao" => a.traducao_regiao = v.trim().into(),
            "zoom" => a.zoom = v.trim().parse().unwrap_or(1.0),
            "abrir_com" => a.abrir_com = v.trim().into(),
            "endereco_completo" => a.endereco_completo = b,
            "sugestoes" => a.sugestoes = b,
            "menu_develop" => a.menu_develop = b,
            "pasta_downloads" => a.pasta_downloads = v.trim().into(),
            "perguntar_download" => a.perguntar_download = b,
            "remover_hist_dias" => a.remover_hist_dias = v.trim().parse().unwrap_or(365),
            "fundo_inicial" => a.fundo_inicial = v.trim().into(),
            "inicial_fechadas" => a.inicial_fechadas = b,
            "leitura_offline" => a.leitura_offline = b,
            "leitor_fonte" => a.leitor_fonte = v.trim().into(),
            "leitor_tam" => a.leitor_tam = v.trim().parse().unwrap_or(20),
            "leitor_tema" => a.leitor_tema = v.trim().into(),
            "autofill_senhas" => a.autofill_senhas = b,
            "autofill_geral" => a.autofill_geral = b,
            "aviso_fraude" => a.aviso_fraude = b,
            "javascript" => a.javascript = b,
            "bloquear_popups" => a.bloquear_popups = b,
            "inicial_favoritos" => a.inicial_favoritos = b,
            "abrir_aba" => a.abrir_aba = v.trim().into(),
            "homepage" => a.homepage = v.trim().into(),
            _ => {}
        }
    }
    a
}
pub fn salvar_ajustes(a: &Ajustes) {
    let b = |x: bool| if x { "1" } else { "0" };
    gravar(
        "ajustes.txt",
        &[
            format!("motor={}", a.motor),
            format!("layout={}", a.layout),
            format!("barra_lateral={}", b(a.barra_lateral)),
            format!("lateral_sobre={}", b(a.lateral_sobre)),
            format!("botao_ajustes={}", b(a.botao_ajustes)),
            format!("cor_na_barra={}", b(a.cor_na_barra)),
            format!("sempre_barra_abas={}", b(a.sempre_barra_abas)),
            format!("barra_favoritos={}", b(a.barra_favoritos)),
            format!("pagina_inicial={}", b(a.pagina_inicial)),
            format!("inicial_frequentes={}", b(a.inicial_frequentes)),
            format!("inicial_privacidade={}", b(a.inicial_privacidade)),
            format!("inicial_leitura={}", b(a.inicial_leitura)),
            format!("bloquear_rastreadores={}", b(a.bloquear_rastreadores)),
            format!("traduzir_oferecer={}", b(a.traduzir_oferecer)),
            format!("sync_pasta={}", limpa(&a.sync_pasta)),
            format!("sync_senhas={}", b(a.sync_senhas)),
            format!("rastreio={}", a.rastreio),
            format!("limpar_ao_fechar={}", b(a.limpar_ao_fechar)),
            format!("suspender_min={}", a.suspender_min),
            format!("pip_auto={}", b(a.pip_auto)),
            format!("liquid_glass={}", b(a.liquid_glass)),
            format!("resumo_servico={}", a.resumo_servico),
            format!("traducao_servico={}", a.traducao_servico),
            format!("traducao_regiao={}", limpa(&a.traducao_regiao)),
            format!("zoom={}", a.zoom),
            format!("abrir_com={}", a.abrir_com),
            format!("endereco_completo={}", b(a.endereco_completo)),
            format!("sugestoes={}", b(a.sugestoes)),
            format!("menu_develop={}", b(a.menu_develop)),
            format!("pasta_downloads={}", a.pasta_downloads),
            format!("perguntar_download={}", b(a.perguntar_download)),
            format!("remover_hist_dias={}", a.remover_hist_dias),
            format!("fundo_inicial={}", a.fundo_inicial),
            format!("inicial_fechadas={}", b(a.inicial_fechadas)),
            format!("leitura_offline={}", b(a.leitura_offline)),
            format!("leitor_fonte={}", a.leitor_fonte),
            format!("leitor_tam={}", a.leitor_tam),
            format!("leitor_tema={}", a.leitor_tema),
            format!("autofill_senhas={}", b(a.autofill_senhas)),
            format!("autofill_geral={}", b(a.autofill_geral)),
            format!("aviso_fraude={}", b(a.aviso_fraude)),
            format!("javascript={}", b(a.javascript)),
            format!("bloquear_popups={}", b(a.bloquear_popups)),
            format!("inicial_favoritos={}", b(a.inicial_favoritos)),
            format!("abrir_aba={}", a.abrir_aba),
            format!("homepage={}", limpa(&a.homepage)),
        ],
    );
}

pub const MOTORES: [(&str, &str, &str); 5] = [
    ("google", "Google", "https://www.google.com/search?q="),
    ("bing", "Bing", "https://www.bing.com/search?q="),
    ("duckduckgo", "DuckDuckGo", "https://duckduckgo.com/?q="),
    ("ecosia", "Ecosia", "https://www.ecosia.org/search?q="),
    ("yahoo", "Yahoo", "https://search.yahoo.com/search?p="),
];
pub fn nome_motor(m: &str) -> &'static str {
    MOTORES.iter().find(|x| x.0 == m).map(|x| x.1).unwrap_or("Google")
}

/// O que a pessoa digitou no campo: endereço ou busca
pub fn para_url(texto: &str, motor: &str) -> String {
    let t = texto.trim();
    if t.is_empty() {
        return String::new();
    }
    let low = t.to_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") || low.starts_with("file:") || low.starts_with("about:") || low.starts_with("edge:") || low.starts_with("view-source:") {
        return t.to_string();
    }
    if low.starts_with("localhost") || low.starts_with("127.") {
        return format!("http://{t}");
    }
    // um caminho do Windows
    if t.len() > 2 && t.as_bytes()[1] == b':' && (t.as_bytes()[2] == b'\\' || t.as_bytes()[2] == b'/') {
        return format!("file:///{}", t.replace('\\', "/"));
    }
    // "@w gato": os atalhos de busca do campo (rapido.rs)
    if let Some((_, url)) = crate::rapido::atalho_de(t) {
        return url;
    }
    let tem_espaco = t.contains(' ');
    let host = t.split(['/', '?', '#']).next().unwrap_or("");
    let parece_dominio = !tem_espaco && host.contains('.') && !host.ends_with('.') && host.split('.').last().map(|x| x.len() >= 2 && x.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or(false);
    if parece_dominio {
        return format!("https://{t}");
    }
    let base = MOTORES.iter().find(|x| x.0 == motor).map(|x| x.2).unwrap_or(MOTORES[0].2);
    format!("{base}{}", codifica(t))
}
pub fn codifica(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            b' ' => o.push('+'),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}
/// a busca que gerou esta URL (para o campo mostrar o termo, como o Safari), se for do motor
pub fn termo_da_busca(url: &str) -> Option<String> {
    for (_, _, base) in MOTORES {
        if let Some(r) = url.strip_prefix(base) {
            let q = r.split('&').next().unwrap_or("");
            return Some(decodifica(q));
        }
    }
    None
}
fn decodifica(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'+' {
            o.push(b' ');
        } else if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                o.push(v);
                i += 3;
                continue;
            }
            o.push(b[i]);
        } else {
            o.push(b[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

// ---------------------------------------------------------------- perfis
pub fn perfis() -> Vec<String> {
    let mut v: Vec<String> = ler("perfis.txt").into_iter().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
    if !v.iter().any(|x| x == "Personal") {
        v.insert(0, "Personal".into());
    }
    v
}
pub fn salvar_perfis(v: &[String]) {
    gravar("perfis.txt", v);
}

// ---------------------------------------------------------------- relatório de privacidade
/// rastreadores conhecidos (o Safari usa a lista do DuckDuckGo; esta é uma lista curta dos mais comuns)
pub const RASTREADORES: &[&str] = &[
    "doubleclick.net",
    "google-analytics.com",
    "googletagmanager.com",
    "googlesyndication.com",
    "googleadservices.com",
    "adservice.google.com",
    "connect.facebook.net",
    "scorecardresearch.com",
    "criteo.com",
    "criteo.net",
    "taboola.com",
    "outbrain.com",
    "hotjar.com",
    "adnxs.com",
    "amazon-adsystem.com",
    "ads-twitter.com",
    "analytics.tiktok.com",
    "bat.bing.com",
    "quantserve.com",
    "rubiconproject.com",
    "pubmatic.com",
    "moatads.com",
    "chartbeat.com",
    "newrelic.com",
    "mixpanel.com",
    "segment.io",
    "clarity.ms",
];
/// (total bloqueado nos últimos 30 dias, por rastreador, sites com rastreadores)
pub fn privacidade() -> (usize, Vec<(String, usize)>, usize) {
    let corte = agora() - 30 * 86400;
    let mut por: HashMap<String, usize> = HashMap::new();
    let mut sites: std::collections::HashSet<String> = Default::default();
    let mut total = 0;
    for l in ler("privacidade.txt") {
        let mut p = l.split('\t');
        let (Some(q), Some(r), Some(s)) = (p.next().and_then(|q| q.parse::<i64>().ok()), p.next(), p.next()) else { continue };
        if q < corte {
            continue;
        }
        total += 1;
        *por.entry(r.to_string()).or_default() += 1;
        sites.insert(s.to_string());
    }
    let mut v: Vec<(String, usize)> = por.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    (total, v, sites.len())
}
pub fn anotar_rastreador(rastreador: &str, site: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(arq("privacidade.txt")) {
        let _ = write!(f, "{}\t{}\t{}\r\n", agora(), rastreador, site);
    }
}
pub fn rastreador_de(url: &str) -> Option<&'static str> {
    let h = dominio(url);
    RASTREADORES.iter().copied().find(|r| h == *r || h.ends_with(&format!(".{r}")))
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn urls() {
        assert_eq!(para_url("apple.com", "google"), "https://apple.com");
        assert_eq!(para_url("gato preto", "bing"), "https://www.bing.com/search?q=gato+preto");
        assert_eq!(para_url("https://x.org/a b", "google"), "https://x.org/a b");
        assert_eq!(dominio("https://www.apple.com/mac"), "apple.com");
        assert_eq!(termo_da_busca("https://www.google.com/search?q=gato+preto&x=1").as_deref(), Some("gato preto"));
        assert_eq!(rastreador_de("https://stats.g.doubleclick.net/x"), Some("doubleclick.net"));
    }
}

// ---------------------------------------------------------------- abas fixadas e última sessão
/// abas fixadas: abrem sozinhas em toda janela nova (como no Safari)
pub fn fixadas() -> Vec<String> {
    ler("fixadas.txt").into_iter().filter(|s| !s.trim().is_empty()).collect()
}
pub fn salvar_fixadas(v: &[String]) {
    gravar("fixadas.txt", &v.iter().map(|s| limpa(s)).collect::<Vec<_>>());
}
/// as abas da última janela fechada (History > Reopen All Windows from Last Session)
/// a última sessão: um arquivo por janela (como o Chrome, todas as janelas abertas ao sair voltam juntas)
fn pasta_sessao() -> PathBuf {
    let p = pasta_do_perfil().join("sessao");
    let _ = std::fs::create_dir_all(&p);
    p
}
pub fn sessao() -> Vec<String> {
    let mut v: Vec<String> = ler("sessao.txt").into_iter().filter(|s| !s.trim().is_empty()).collect();
    if let Ok(rd) = std::fs::read_dir(pasta_sessao()) {
        let mut arqs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        arqs.sort();
        for a in arqs {
            if let Ok(s) = std::fs::read_to_string(&a) {
                v.extend(s.lines().filter(|l| !l.trim().is_empty()).map(str::to_string));
            }
        }
    }
    v
}
/// grava as abas desta janela na sessão (id = o processo)
pub fn salvar_sessao_janela(id: u32, v: &[String]) {
    let p = pasta_sessao().join(format!("{id}.txt"));
    if v.is_empty() {
        let _ = std::fs::remove_file(p);
    } else {
        let _ = std::fs::write(p, v.iter().map(|s| limpa(s)).collect::<Vec<_>>().join("\r\n"));
    }
}
/// esta janela foi fechada de propósito (ficaram outras): não volta na próxima abertura
pub fn apagar_sessao_janela(id: u32) {
    let _ = std::fs::remove_file(pasta_sessao().join(format!("{id}.txt")));
}
/// a 1ª janela do perfil abriu: os arquivos das janelas da última vez viram "a sessão anterior" (sessao.txt,
/// substituindo a de antes). Sem isso as sessões de várias aberturas se somavam no "Reabrir todas as janelas"
pub fn virar_sessao_anterior() {
    let Ok(rd) = std::fs::read_dir(pasta_sessao()) else { return };
    let mut arqs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "txt")).collect();
    if arqs.is_empty() {
        return;
    }
    arqs.sort();
    let mut v: Vec<String> = Vec::new();
    for a in &arqs {
        if let Ok(s) = std::fs::read_to_string(a) {
            v.extend(s.lines().filter(|l| !l.trim().is_empty()).map(str::to_string));
        }
    }
    gravar("sessao.txt", &v);
    for a in &arqs {
        let _ = std::fs::remove_file(a);
    }
}
/// a sessão foi reaberta: começa uma nova
pub fn limpar_sessao() {
    let _ = std::fs::remove_file(arq("sessao.txt"));
    let _ = std::fs::remove_dir_all(pasta_sessao());
}

/// sugestões do campo de endereço: favoritos e histórico que batem com o que foi digitado
pub fn sugestoes(q: &str, favs: &[Link], hist: &[Link], max: usize) -> Vec<Link> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut vistos = std::collections::HashSet::new();
    let mut pontos: Vec<(i32, Link)> = Vec::new();
    let mut freq: std::collections::HashMap<String, i32> = std::collections::HashMap::new();
    for l in hist {
        *freq.entry(l.url.clone()).or_default() += 1;
    }
    for (fav, l) in favs.iter().map(|l| (true, l)).chain(hist.iter().map(|l| (false, l))) {
        if !vistos.insert(l.url.clone()) {
            continue;
        }
        let d = dominio(&l.url).to_lowercase();
        let d_sem = d.trim_start_matches("www.").to_string();
        let t = l.titulo.to_lowercase();
        let u = l.url.to_lowercase();
        let mut p = if d_sem.starts_with(&q) || d.starts_with(&q) {
            100
        } else if t.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&q)) {
            60
        } else if u.contains(&q) || t.contains(&q) {
            30
        } else {
            continue;
        };
        if fav {
            p += 20;
        }
        p += freq.get(&l.url).copied().unwrap_or(0).min(30);
        pontos.push((p, l.clone()));
    }
    pontos.sort_by(|a, b| b.0.cmp(&a.0));
    pontos.into_iter().take(max).map(|x| x.1).collect()
}

/// a URL da busca no motor escolhido (a linha "Buscar" das sugestões)
pub fn url_de_busca(q: &str, motor: &str) -> String {
    let base = MOTORES.iter().find(|x| x.0 == motor).map(|x| x.2).unwrap_or(MOTORES[0].2);
    format!("{base}{}", codifica(q.trim()))
}

/// extensões que não aparecem na barra (continuam ligadas)
pub fn extensoes_ocultas() -> Vec<String> {
    ler("extensoes_ocultas.txt").into_iter().filter(|x| !x.trim().is_empty()).collect()
}
pub fn salvar_extensoes_ocultas(v: &[String]) {
    gravar("extensoes_ocultas.txt", v);
}

// ---------------------------------------------------------------- Ajustes > Sites
/// permissões dadas por site: (domínio, tipo, permitido)
pub fn permissoes() -> Vec<(String, String, bool)> {
    ler("permissoes.txt")
        .iter()
        .filter_map(|l| {
            let mut p = l.split('\t');
            Some((p.next()?.to_string(), p.next()?.to_string(), p.next()? == "1"))
        })
        .collect()
}
pub fn salvar_permissoes(v: &[(String, String, bool)]) {
    gravar("permissoes.txt", &v.iter().map(|(d, k, s)| format!("{d}\t{k}\t{}", if *s { 1 } else { 0 })).collect::<Vec<_>>());
}
/// as respostas dadas numa janela privada: só na memória (cada janela é um processo, somem ao fechar)
static PERMISSOES_SESSAO: std::sync::Mutex<Vec<(String, String, bool)>> = std::sync::Mutex::new(Vec::new());
pub fn permissao(dom: &str, tipo: &str) -> Option<bool> {
    let da_sessao = PERMISSOES_SESSAO.lock().ok().and_then(|v| v.iter().find(|x| x.0 == dom && x.1 == tipo).map(|x| x.2));
    da_sessao.or_else(|| permissoes().into_iter().find(|x| x.0 == dom && x.1 == tipo).map(|x| x.2))
}
/// a janela privada lembra a resposta até fechar, sem gravar nada no perfil
pub fn guardar_permissao_sessao(dom: &str, tipo: &str, sim: bool) {
    if let Ok(mut v) = PERMISSOES_SESSAO.lock() {
        v.retain(|x| !(x.0 == dom && x.1 == tipo));
        v.push((dom.to_string(), tipo.to_string(), sim));
    }
}
pub fn guardar_permissao(dom: &str, tipo: &str, sim: bool) {
    let mut v = permissoes();
    v.retain(|x| !(x.0 == dom && x.1 == tipo));
    v.push((dom.to_string(), tipo.to_string(), sim));
    salvar_permissoes(&v);
}
/// zoom lembrado por site
pub fn zoom_sites() -> Vec<(String, f64)> {
    ler("zoom_sites.txt").iter().filter_map(|l| l.split_once('\t').and_then(|(d, z)| Some((d.to_string(), z.parse().ok()?)))).collect()
}
pub fn guardar_zoom(dom: &str, z: f64) {
    let mut v = zoom_sites();
    v.retain(|x| x.0 != dom);
    if (z - 1.0).abs() > 0.001 {
        v.push((dom.to_string(), z));
    }
    gravar("zoom_sites.txt", &v.iter().map(|(d, z)| format!("{d}\t{z}")).collect::<Vec<_>>());
}
pub fn remover_zoom(dom: &str) {
    guardar_zoom(dom, 1.0);
}
/// sites que abrem no Leitor sozinhos
pub fn leitor_sites() -> Vec<String> {
    ler("leitor_sites.txt").into_iter().filter(|x| !x.trim().is_empty()).collect()
}
pub fn alternar_leitor_site(dom: &str) {
    let mut v = leitor_sites();
    if v.iter().any(|x| x == dom) {
        v.retain(|x| x != dom);
    } else {
        v.push(dom.to_string());
    }
    gravar("leitor_sites.txt", &v);
}

// ---------------------------------------------------------------- Grupos de Abas
/// (nome, endereços das abas)
pub fn grupos() -> Vec<(String, Vec<String>)> {
    ler("grupos.txt")
        .iter()
        .filter_map(|l| {
            let mut p = l.split('\t');
            let n = p.next()?.to_string();
            (!n.is_empty()).then(|| (n, p.filter(|x| !x.is_empty()).map(str::to_string).collect()))
        })
        .collect()
}
pub fn salvar_grupos(v: &[(String, Vec<String>)]) {
    gravar("grupos.txt", &v.iter().map(|(n, us)| std::iter::once(limpa(n)).chain(us.iter().map(|u| limpa(u))).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>());
}

/// "Apagar cookies e dados dos sites ao fechar": marcado ao fechar a última janela, feito na próxima abertura (o motor
/// já fechou quando a janela some)
pub fn limpeza_pendente() -> bool {
    arq("limpar_pendente.txt").exists()
}
/// Destaques: trechos marcados nas páginas (endereço, texto); voltam marcados ao abrir a página de novo
pub fn destaques() -> Vec<(String, String)> {
    ler("destaques.txt").iter().filter_map(|l| l.split_once('\t').map(|(u, t)| (u.to_string(), t.to_string()))).collect()
}
pub fn guardar_destaque(url: &str, texto: &str) {
    let mut v = ler("destaques.txt");
    let linha = format!("{}\t{}", limpa(url), limpa(texto));
    if !v.contains(&linha) {
        v.insert(0, linha);
        v.truncate(500);
        gravar("destaques.txt", &v);
    }
}
pub fn marcar_limpeza(sim: bool) {
    if sim {
        gravar("limpar_pendente.txt", &["1".to_string()]);
    } else {
        let _ = std::fs::remove_file(arq("limpar_pendente.txt"));
    }
}


/// Senhas: os sites em que o usuário pediu para nunca salvar
pub fn senha_nunca(site: &str) -> bool {
    ler("senhas_nunca.txt").iter().any(|x| x == site)
}
pub fn marcar_senha_nunca(site: &str) {
    let mut v = ler("senhas_nunca.txt");
    if !v.iter().any(|x| x == site) {
        v.push(limpa(site));
        gravar("senhas_nunca.txt", &v);
    }
}
/// as senhas apagadas neste PC (ids): a sincronização não as traz de volta de outro PC
pub fn senhas_apagadas() -> Vec<String> {
    ler("senhas_apagadas.txt").into_iter().filter(|x| !x.trim().is_empty()).collect()
}
pub fn anotar_senha_apagada(id: &str) {
    let mut v = senhas_apagadas();
    if !v.iter().any(|x| x == id) {
        v.push(limpa(id));
        gravar("senhas_apagadas.txt", &v);
    }
}

/// quando as extensões foram conferidas na loja pela última vez
pub fn ext_verificado() -> i64 {
    ler("ext_verificado.txt").first().and_then(|x| x.trim().parse().ok()).unwrap_or(0)
}
pub fn marcar_ext_verificado() {
    gravar("ext_verificado.txt", &[agora().to_string()]);
}
