//! Ajustes > Transparência e Efeitos > Animações líquidas > "Sem animações líquidas em…": os programas que ficam sem
//! as molas, a lente, o brilho do toque e o elástico do rust-glass (vidro_animacoes_sem, nomes de .exe separados por
//! "|"). Os apps do WacOS leem a lista sozinhos (comum::liquido relê os ajustes a cada 2 s) e voltam às animações e
//! ao vidro de antes sem reiniciar; nos outros programas o Shell desenha os menus deles do jeito de antes.
use comum::*;

use crate::modelo::*;
use crate::paginas::*;
use crate::rebuild;

const CHAVE: &str = "vidro_animacoes_sem";

/// os apps do WacOS que dá para tirar das animações líquidas (nome visível, .exe)
const APPS_WACOS: &[(&str, &str)] = &[
    ("Finder", nomes::EXE_FINDER),
    ("Safari", nomes::EXE_SAFARI),
    ("Notas", nomes::EXE_NOTES),
    ("Ajustes", nomes::EXE_SETTINGS),
    ("Calendário", nomes::EXE_CALENDAR),
    ("Lembretes", nomes::EXE_REMINDERS),
    ("Contatos", nomes::EXE_CONTACTS),
    ("Fotos", nomes::EXE_PHOTOS),
    ("Música", nomes::EXE_MUSIC),
    ("Mapas", nomes::EXE_MAPS),
    ("Tempo", nomes::EXE_WEATHER),
    ("Relógio", nomes::EXE_CLOCK),
    ("Calculadora", nomes::EXE_CALCULATOR),
    ("TextEdit", nomes::EXE_TEXTEDIT),
    ("Pré-visualização", nomes::EXE_PREVIEW),
    ("QuickTime Player", nomes::EXE_QUICKTIME),
    ("Monitor de Atividade", nomes::EXE_MONITOR),
    ("Utilitário de Arquivo", nomes::EXE_ARCHIVE),
    ("App Store", nomes::EXE_APPSTORE),
    ("Captura de Tela", nomes::EXE_SCREENSHOT),
    ("Terminal", nomes::EXE_TERMINAL),
];

/// a lista gravada, em minúsculas
pub fn lista() -> Vec<String> {
    crate::setting(CHAVE, "").split(['|', ',']).map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect()
}
fn gravar(v: &[String]) {
    crate::set_setting(CHAVE, &v.join("|"));
    comum::liquido::recarregar(); // o próprio Ajustes, se ele entrou ou saiu da lista
    rebuild();
}
fn acrescentar(exe: &str) {
    let e = exe.trim().to_lowercase();
    if !e.ends_with(".exe") || e.contains(['|', ',', '\n', '\r']) || e == "wacosshell.exe" {
        return;
    }
    let mut v = lista();
    if !v.contains(&e) {
        v.push(e);
        gravar(&v);
    }
}
fn tirar(exe: &str) {
    let v: Vec<String> = lista().into_iter().filter(|x| x != exe).collect();
    gravar(&v);
}
/// o nome visível de um .exe da lista (o app do WacOS pelo nome dele; os outros pelo arquivo)
fn nome(exe: &str) -> String {
    APPS_WACOS.iter().find(|(_, e)| e.eq_ignore_ascii_case(exe)).map(|(n, _)| tr(n)).unwrap_or_else(|| exe.to_string())
}

/// a linha que leva à página (logo abaixo de "Animações líquidas")
pub fn linha(ativa: bool) -> Row {
    let mut r = link_subpagina_v("Sem animações líquidas em…", "Sem animações líquidas em…", pagina, 0xE8BB, C_GRAY, || {
        let n = lista().len();
        if n == 0 { tr("Nenhum") } else { n.to_string() }
    });
    r.enabled = ativa;
    r
}
pub fn pagina() -> Page {
    let mut p = Page::default();
    let ja = lista();
    let mut gr = g(vec![], "Sem animações líquidas em…", "Estes apps ficam sem as molas, a lente dos controles, o brilho do toque e o elástico da rolagem: usam as animações e o vidro de antes. Os apps do WacOS mudam na hora; nos outros programas vale para os menus que o WacOS desenha.");
    for exe in &ja {
        let e2 = exe.clone();
        gr.rows.push(button(&nome(exe), "Remover", move || tirar(&e2), ""));
    }
    if gr.rows.is_empty() {
        gr.rows.push(note("Nenhum app na lista."));
    }
    p.groups.push(gr);
    p.groups.push(plain(buttons(vec![("Escolher Programa…", f0(|| {
        if let Some(path) = app2d::pick_file(false, &[("Programas", "*.exe")], None, None) {
            if let Some(n) = std::path::Path::new(&path).file_name().and_then(|s| s.to_str()) {
                acrescentar(n);
            }
        }
    }))])));
    let abertos: Vec<String> = crate::excluidas::apps_abertos_com(true).into_iter().filter(|e| !ja.contains(e)).collect();
    if !abertos.is_empty() {
        let mut ga = g(vec![], "Apps abertos", "Toque em Adicionar para tirar as animações líquidas do app.");
        for e in abertos {
            let e2 = e.clone();
            ga.rows.push(button(&nome(&e), "Adicionar", move || acrescentar(&e2), ""));
        }
        p.groups.push(ga);
    }
    let mut gw = g(vec![], "Apps do WacOS", "");
    for (n, e) in APPS_WACOS {
        let e = e.to_lowercase();
        if ja.contains(&e) {
            continue;
        }
        gw.rows.push(button(&tr(n), "Adicionar", move || acrescentar(&e), ""));
    }
    if !gw.rows.is_empty() {
        p.groups.push(gw);
    }
    p
}
