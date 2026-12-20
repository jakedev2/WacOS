//! Os símbolos do WacOS pelo nome do SF Symbol do macOS: o glifo da SF Pro que o usuário baixou da Apple
//! (sf_simbolos) e, sem ela, o desenho próprio (simbolo_vetor). Os .svg da Apple saíram do repositório; o leitor de
//! .svg que sobrou só serve ao gerador das impressões (sf_simbolos::gerar_impressoes), com os .svg locais do PC de
//! quem gera.

use std::path::PathBuf;

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

use crate::{pt, Global, RectF};


static DIR: Global<Option<PathBuf>> = Global::new(None);

/// pasta com .svg locais (só para o gerador das impressões; padrão: icones\simbolos de uma instalação antiga)
pub fn dir() -> PathBuf {
    DIR.get().get_or_insert_with(|| crate::install_dir().join("icones").join("simbolos")).clone()
}
pub fn set_dir(p: PathBuf) {
    *DIR.get() = Some(p);
}

fn attr(t: &str, chave: &str) -> f32 {
    t.find(chave)
        .map(|p| {
            let s = &t[p + chave.len()..];
            let fim = s.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(s.len());
            s[..fim].parse().unwrap_or(0.0)
        })
        .unwrap_or(0.0)
}

/// o .svg `arq` como geometria, sem cache e sem tocar no estado global (sf_simbolos usa numa thread própria)
pub(crate) unsafe fn geometria_arquivo(f: &ID2D1Factory, arq: &std::path::Path, modo: D2D1_FILL_MODE) -> Option<ID2D1PathGeometry> {
    let t = std::fs::read_to_string(arq).ok()?;
    ler(f, &t, &[], None, modo)
}
unsafe fn ler(f: &ID2D1Factory, t: &str, secundarias: &[usize], parte: Option<bool>, modo: D2D1_FILL_MODE) -> Option<ID2D1PathGeometry> {
    let w = attr(&t, "width='");
    let h = attr(&t, "height='");
    let d = t.find(" d='")?;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let fim = t[d + 4..].find('\'')? + d + 4;
    let path = &t[d + 4..fim];
    let geo = f.CreatePathGeometry().ok()?;
    let sink = geo.Open().ok()?;
    sink.SetFillMode(modo);
    let b = path.as_bytes();
    let mut i = 0usize;
    let num = |i: &mut usize| -> f32 {
        while *i < b.len() && matches!(b[*i], b' ' | b',' | b'\n' | b'\r' | b'\t') {
            *i += 1;
        }
        let ini = *i;
        if *i < b.len() && (b[*i] == b'-' || b[*i] == b'+') {
            *i += 1;
        }
        while *i < b.len() && (b[*i].is_ascii_digit() || b[*i] == b'.' || b[*i] == b'e' || b[*i] == b'E') {
            *i += 1;
        }
        path[ini..*i].parse().unwrap_or(0.0)
    };
    let ponto = |i: &mut usize| {
        let x = num(i);
        let y = num(i);
        pt(x, h - y)
    };
    let mut aberto = false;
    // figura atual (-1 antes do primeiro M) e se ela entra nesta parte; as fora pulam os números (o `_` anda um a um)
    let mut fig: i32 = -1;
    let mut usa = true;
    while i < b.len() {
        match b[i] {
            b'M' => {
                i += 1;
                if aberto {
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    aberto = false;
                }
                fig += 1;
                usa = parte.map_or(true, |s| secundarias.contains(&(fig as usize)) == s);
                if usa {
                    sink.BeginFigure(ponto(&mut i), D2D1_FIGURE_BEGIN_FILLED);
                    aberto = true;
                }
            }
            b'L' | b'Q' if !usa => i += 1,
            b'L' => {
                i += 1;
                sink.AddLine(ponto(&mut i));
            }
            b'Q' => {
                i += 1;
                let a = ponto(&mut i);
                let c = ponto(&mut i);
                sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: a, point2: c });
            }
            b'Z' => {
                i += 1;
                if aberto {
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                }
                aberto = false;
            }
            _ => i += 1,
        }
    }
    if aberto {
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
    }
    sink.Close().ok()?;
    Some(geo)
}

/// Desenha o símbolo `nome` centralizado em `caixa` (mantendo a proporção): o SF Symbol da SF Pro que o usuário
/// baixou da Apple e, sem ela, o desenho próprio do WacOS (simbolo_vetor). false se nenhum dos dois existir.
pub unsafe fn draw(rt: &ID2D1RenderTarget, nome: &str, caixa: RectF, b: &ID2D1Brush) -> bool {
    if nome.is_empty() {
        return false;
    }
    if crate::sf_simbolos::draw(rt, nome, caixa, b, crate::sf_simbolos::REGULAR, 0.0) {
        return true;
    }
    crate::simbolo_vetor::draw(rt, nome, caixa, b, 0.0, 0.45)
}
/// a largura do símbolo desenhado com a altura `h` (a caixa justa, sem sobra dos lados); None sem o símbolo
pub unsafe fn largura(f: &ID2D1Factory, nome: &str, h: f32) -> Option<f32> {
    crate::simbolo_vetor::largura(f, nome, h)
}
/// como `draw`, com o contorno engrossado `peso` px (na tela) de cada lado: deixa um símbolo regular semibold
pub unsafe fn draw_peso(rt: &ID2D1RenderTarget, nome: &str, caixa: RectF, b: &ID2D1Brush, peso: f32) -> bool {
    if nome.is_empty() {
        return false;
    }
    if crate::sf_simbolos::draw(rt, nome, caixa, b, crate::sf_simbolos::REGULAR, peso) {
        return true;
    }
    crate::simbolo_vetor::draw(rt, nome, caixa, b, peso, 0.45)
}
/// Como `draw`, em camadas, como a renderização "hierárquica" dos SF Symbols: a camada secundária do desenho
/// próprio sai com `opacidade2` (a fonte não separa as camadas, então aqui vale o desenho próprio quando ele tem
/// uma). `secundarias` ficou do tempo dos .svg (índices das figuras) e só diz se há camada secundária.
pub unsafe fn draw_camadas(rt: &ID2D1RenderTarget, nome: &str, caixa: RectF, b: &ID2D1Brush, secundarias: &[usize], opacidade2: f32) -> bool {
    if secundarias.is_empty() || nome.is_empty() {
        return draw(rt, nome, caixa, b);
    }
    crate::simbolo_vetor::draw(rt, nome, caixa, b, 0.0, opacidade2) || draw(rt, nome, caixa, b)
}

/// O SF Symbol que o macOS mostra no lugar de cada ícone da Segoe MDL2/Fluent que o WacOS usava: o primeiro nome
/// é o do macOS; os seguintes são parentes aceitáveis (o .fill ou o contorno) para quando a SF Pro instalada não
/// resolve o primeiro. Uma linha por glifo; sem par, o glifo da Segoe continua.
pub fn de_segoe(cp: u16) -> &'static [&'static str] {
    match cp {
        0xE700 => &["line.3.horizontal", "list.bullet"],
        0xE701 => &["wifi"],
        0xE702 => &["bluetooth"],
        0xE706 => &["sun.max", "sun.max.fill"],
        0xE708 => &["moon.fill"],
        0xE70D => &["chevron.down"],
        0xE70E => &["chevron.up", "chevron.compact.up"],
        0xE70F | 0xE8AC => &["pencil", "square.and.pencil"],
        0xE710 => &["plus"],
        0xE711 | 0xE8BB => &["xmark"],
        0xE712 => &["ellipsis", "ellipsis.circle"],
        0xE713 => &["gearshape", "gearshape.fill"],
        0xE714 => &["video", "video.fill"],
        0xE715 => &["envelope", "envelope.fill"],
        0xE716 => &["person.2", "person.2.fill"],
        0xE718 => &["pin"],
        0xE719 => &["bag", "bag.fill"],
        0xE71B => &["link"],
        0xE71D | 0xE80A => &["square.grid.2x2"],
        0xE71F => &["minus.magnifyingglass"],
        0xE720 => &["mic", "microphone.fill"],
        0xE721 => &["magnifyingglass"],
        0xE722 => &["camera", "camera.fill"],
        0xE723 => &["paperclip"],
        0xE724 => &["paperplane", "paperplane.fill"],
        0xE72A => &["arrow.forward", "chevron.right"],
        0xE72B => &["arrow.backward", "chevron.left"],
        0xE72C => &["arrow.clockwise", "arrow.counterclockwise"],
        0xE72D => &["square.and.arrow.up"],
        0xE72E => &["lock.fill"],
        0xE734 => &["star"],
        0xE735 => &["star.fill"],
        0xE73E => &["checkmark"],
        0xE749 => &["printer", "printer.fill"],
        0xE74D => &["trash"],
        0xE74E => &["square.and.arrow.down"],
        0xE74F => &["speaker.slash.fill"],
        0xE753 => &["icloud", "icloud.fill"],
        0xE756 => &["terminal"],
        0xE765 => &["keyboard", "keyboard.fill"],
        0xE767 => &["speaker.wave.3.fill"],
        0xE768 => &["play.fill"],
        0xE769 => &["pause.fill"],
        0xE76B => &["chevron.left"],
        0xE76C => &["chevron.right"],
        0xE774 => &["globe"],
        0xE77A => &["pin.slash"],
        0xE77B => &["person.crop.circle"],
        0xE77F => &["doc.on.clipboard"],
        0xE785 => &["lock.open"],
        0xE787 => &["calendar"],
        0xE78B => &["macwindow.badge.plus", "macwindow"],
        0xE790 => &["paintpalette"],
        0xE7A6 => &["arrow.uturn.backward"],
        0xE7A7 => &["arrow.uturn.forward"],
        0xE7A8 => &["crop"],
        0xE7AC | 0xE8E5 => &["arrow.up.forward.app"],
        0xE7AD => &["rotate.right"],
        0xE7B3 | 0xE890 => &["eye"],
        0xE7B8 => &["shippingbox"],
        0xE7C1 => &["flag"],
        0xE7C3 | 0xE8A5 => &["doc", "doc.text"],
        0xE7C4 => &["rectangle.3.group"],
        0xE7E8 => &["power"],
        0xE7F4 => &["desktopcomputer"],
        0xE7F6 => &["headphones"],
        0xE7F8 => &["laptopcomputer", "desktopcomputer"],
        0xE7FC => &["gamecontroller", "gamecontroller.fill"],
        0xE80F => &["house"],
        0xE81C => &["clock.arrow.circlepath", "clock.arrow.trianglehead.counterclockwise.rotate.90"],
        0xE823 => &["clock"],
        0xE838 | 0xE8B7 => &["folder"],
        0xE88E => &["externaldrive", "externaldrive.fill"],
        0xE892 => &["backward.fill"],
        0xE893 => &["forward.fill"],
        0xE895 => &["arrow.triangle.2.circlepath"],
        0xE896 => &["arrow.down.circle", "arrow.down.circle.fill"],
        0xE8A3 => &["plus.magnifyingglass"],
        0xE8A7 => &["macwindow.on.rectangle"],
        0xE8B1 => &["shuffle"],
        0xE8B3 => &["checklist"],
        0xE8C6 => &["scissors"],
        0xE8C8 => &["doc.on.doc"],
        0xE8CB => &["arrow.up.arrow.down"],
        0xE8D2 => &["textformat"],
        0xE8D6 | 0xEC4F => &["music.note"],
        0xE8D7 => &["lock.shield", "lock.shield.fill"],
        0xE8E4 => &["text.alignleft"],
        0xE8EC => &["tag"],
        0xE8ED => &["repeat.1"],
        0xE8EE => &["repeat"],
        0xE8F4 => &["folder.badge.plus"],
        0xE8FD => &["list.bullet"],
        0xE90F => &["wrench.and.screwdriver"],
        0xE91B => &["photo", "photo.fill"],
        0xE921 => &["minus"],
        0xE945 => &["bolt.fill"],
        0xE946 => &["info.circle", "info.circle.fill"],
        0xE968 => &["network"],
        0xEA18 => &["shield", "lock.shield.fill"],
        0xEA86 => &["puzzlepiece"],
        0xEB51 => &["heart"],
        0xEB52 => &["heart.fill"],
        0xEDA2 => &["internaldrive", "internaldrive.fill"],
        // os que o WacOS também usa, pelo contexto de cada lugar (Ajustes, App Store, Safari, Música, Preview...)
        0xE705 => &["lock.shield", "lock.shield.fill"],
        0xE707 => &["location.fill"],
        0xE709 => &["airplane"],
        0xE717 => &["phone.fill"],
        0xE71E => &["magnifyingglass"],
        0xE739 => &["rectangle"],
        0xE73F | 0xE9A6 => &["arrow.down.right.and.arrow.up.left"],
        0xE740 => &["arrow.up.left.and.arrow.down.right"],
        0xE748 => &["person.2", "person.2.fill"],
        0xE76D => &["pencil.tip", "pencil"],
        0xE76E => &["face.smiling"],
        0xE771 => &["paintbrush"],
        0xE772 => &["keyboard", "keyboard.fill"],
        0xE776 => &["accessibility"],
        0xE777 => &["arrow.counterclockwise"],
        0xE779 => &["person.text.rectangle", "person.crop.circle"],
        0xE78C => &["square.and.arrow.down"],
        0xE793 => &["circle.lefthalf.filled"],
        0xE7BC => &["eyeglasses"],
        0xE7BE => &["graduationcap"],
        0xE7E6 => &["highlighter"],
        0xE7EF => &["terminal"],
        0xE7F0 => &["captions.bubble", "captions.bubble.fill"],
        0xE7F5 => &["hifispeaker", "airplay.audio"],
        0xE805 => &["figure.run"],
        0xE821 => &["briefcase", "briefcase.fill"],
        0xE82D | 0xE8A4 => &["book"],
        0xE839 => &["network"],
        0xE83D => &["shield.lefthalf.filled", "lock.shield.fill"],
        0xE83F => &["battery.100percent"],
        0xE840 => &["pin"],
        0xE850 => &["battery.0percent"],
        0xE8A0 => &["sidebar.left"],
        0xE8A9 | 0xF168 => &["square.on.square"],
        0xE8B9 | 0xEB9F => &["photo", "photo.fill"],
        0xE8BD => &["message"],
        0xE8C1 => &["textformat"],
        0xE8C7 => &["creditcard"],
        0xE8E2 => &["text.alignright"],
        0xE8E3 => &["text.aligncenter"],
        0xE8EF => &["plus.forwardslash.minus"],
        0xE909 => &["globe"],
        0xE90E => &["dock.rectangle"],
        0xE916 => &["stopwatch"],
        0xE928 => &["touchid"],
        0xE93C => &["square.stack"],
        0xE943 => &["chevron.left.forwardslash.chevron.right"],
        0xE950 => &["cpu"],
        0xE95E => &["heart"],
        0xE964 => &["memorychip"],
        0xE977 => &["desktopcomputer"],
        0xE993 => &["speaker.fill"],
        0xE995 => &["speaker.wave.3.fill"],
        0xE99A => &["sparkles"],
        0xE9D9 => &["waveform.path.ecg"],
        0xE9E9 => &["switch.2"],
        0xEA3A => &["circle"],
        0xEA8F => &["alarm"],
        0xEC15 => &["rectangle.on.rectangle"],
        0xED1A => &["eye.slash"],
        0xED3C => &["gobackward.10"],
        0xED3D => &["goforward.10"],
        0xEE56 => &["signature"],
        0xEFA5 => &["rectangle.and.hand.point.up.left.fill"],
        0xF012 => &["archivebox"],
        0xF0E2 => &["square.grid.3x3.fill"],
        0xF413 => &["plus.square.on.square", "doc.on.doc"],
        // Bluetooth (classe do aparelho), Mouse e a unidade de temperatura do Ajustes; o telefone da barra de menus
        0xE8EA => &["iphone"],
        0xE962 => &["computermouse", "computermouse.fill"],
        0xE9CA => &["thermometer.medium"],
        _ => &[],
    }
}
/// o nome do SF Symbol para o glifo `cp` da Segoe que a SF Pro instalada tem; None sem a fonte ou sem par
pub fn segoe_resolvido(cp: u16) -> Option<&'static str> {
    de_segoe(cp).iter().copied().find(|n| crate::sf_simbolos::tem(n))
}
/// Desenha no lugar do glifo `cp` da Segoe o SF Symbol do macOS, no tamanho de fonte `em` (o mesmo da Segoe que
/// estava ali), centrado em `centro`. false sem a fonte ou sem par: quem chama desenha o glifo da Segoe de antes.
/// Uma linha em cada lugar: `if !simbolo::segoe(rt, g, centro, tam, &brush) { ...DrawText antigo... }`
pub unsafe fn segoe(rt: &ID2D1RenderTarget, cp: u16, centro: (f32, f32), em: f32, b: &ID2D1Brush) -> bool {
    // Leopard e System 1 ficam com os ícones da época deles; WACOS_ICONES_SEGOE=1 mostra os glifos antigos (para
    // comparar antes e depois)
    if crate::leopard::on() || crate::tema::system1() || std::env::var("WACOS_ICONES_SEGOE").is_ok_and(|v| v == "1") {
        return false;
    }
    // na ordem da tabela: o nome do macOS pela fonte, senão o desenho próprio dele, e só então os parentes (um .fill
    // no lugar de um contorno muda o estilo do lugar, então vem depois do desenho do nome certo)
    let h = em * 0.46;
    let caixa = crate::rf(centro.0 - h, centro.1 - h, centro.0 + h, centro.1 + h);
    for n in de_segoe(cp) {
        // a Segoe e o SF têm alturas parecidas no mesmo tamanho de fonte; o SF fica 8 % menor para casar a caixa
        if crate::sf_simbolos::tem(n) && crate::sf_simbolos::draw_em(rt, n, centro, em * 0.92, b, crate::sf_simbolos::REGULAR) {
            return true;
        }
        if crate::simbolo_vetor::desenho(n).is_some() && crate::simbolo_vetor::draw(rt, n, caixa, b, 0.0, 0.45) {
            return true;
        }
    }
    false
}
/// Para os desenhos de texto dos apps e do Shell: se `t` é um glifo só da Segoe (área de uso privado) e o formato
/// `f` é o da fonte de ícones, desenha no lugar o SF Symbol (ou o desenho próprio) na posição que o glifo teria pelo
/// alinhamento do formato. true quando desenhou; quem chama só desenha o texto se vier false.
pub unsafe fn texto_icone(rt: &ID2D1RenderTarget, t: &str, f: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat, r: RectF, b: &ID2D1Brush) -> bool {
    use windows::Win32::Graphics::DirectWrite::*;
    let mut it = t.encode_utf16();
    let (Some(cp), None) = (it.next(), it.next()) else { return false };
    if !(0xE000..=0xF8FF).contains(&cp) || de_segoe(cp).is_empty() {
        return false;
    }
    let n = f.GetFontFamilyNameLength() as usize;
    let mut nome = vec![0u16; n + 1];
    if f.GetFontFamilyName(&mut nome).is_err() {
        return false;
    }
    let fam = String::from_utf16_lossy(&nome[..n]);
    if !(fam.contains("Segoe Fluent") || fam.contains("Segoe MDL2") || fam.contains("Segoe UI Symbol")) {
        return false;
    }
    let em = f.GetFontSize();
    let cx = match f.GetTextAlignment() {
        DWRITE_TEXT_ALIGNMENT_LEADING => r.left + em / 2.0,
        DWRITE_TEXT_ALIGNMENT_TRAILING => r.right - em / 2.0,
        _ => (r.left + r.right) / 2.0,
    };
    let cy = match f.GetParagraphAlignment() {
        DWRITE_PARAGRAPH_ALIGNMENT_NEAR => r.top + em * 0.6,
        DWRITE_PARAGRAPH_ALIGNMENT_FAR => r.bottom - em * 0.6,
        _ => (r.top + r.bottom) / 2.0,
    };
    segoe(rt, cp, (cx, cy), em, b)
}
