//! widgets.cpp: os widgets da mesa, como no macOS Sequoia: Relógio Mundial, Tempo, Relógio, Calendário e Nascer do Sol.
//! Ficam logo acima da área de trabalho (abaixo de todas as janelas), arrastáveis; posições em ajustes.txt.
//! Medidas da referência (Sequoia, 0,72 px por pt): pequeno 170 × 170 pt, médio 356 × 170 pt, 16 pt entre eles,
//! canto de 21 pt.
//! The Weather widget shares the Weather app's sky. Other widgets use the theme's colors and glass.
//! O tempo vem do Open-Meteo (sem chave), a cada 15 min, para a cidade em ajustes.txt (padrão: a do fuso do Windows);
//! a última resposta fica em %APPDATA%\Shell\tempo.json para aparecer já ao ligar.
//! Modo foto: --painel=widgets (lê o tempo.json, não busca nada nem grava).
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use comum::weather_sky::{self, Sky, SkyPhotos};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Foundation::Numerics::Matrix3x2;
use comum::windows::Win32::System::Registry::{RegGetValueW, HKEY_CLASSES_ROOT, RRF_RT_REG_SZ};
use comum::windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use comum::windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use comum::windows::Win32::System::Time::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, backdrop, central, ilha, liquid, log, mesa, shell, ui};

const SMALL: f32 = 170.0;
const MEDIUM: f32 = 356.0;
const LARGE: f32 = MEDIUM;
const GAP: f32 = 16.0;
const RADIUS_SEQ: f32 = 21.0;
const MARGIN: f32 = 16.0;
const WM_WX_READY: u32 = WM_APP + 60;
const WM_WG_FRAME: u32 = WM_APP + 61;
const WM_WG_DESK: u32 = WM_APP + 62;
const WM_WG_MUSIC: u32 = WM_APP + 63;
const TIMER_WEATHER_MOTION: usize = 3;
const PI: f32 = std::f32::consts::PI;
const PITCH: f32 = SMALL + GAP;
const SPRING_RESPONSE: f32 = 0.40;
const SPRING_DAMPING: f32 = 0.86;
/// "Animações líquidas": os widgets abrem espaço e assentam na mola SMOOTH do rust-glass (0,38 s, 0,86)
fn mola_resp() -> f32 {
    if comum::liquido::em_tudo() {
        comum::liquido::Tuning::SMOOTH.response
    } else {
        SPRING_RESPONSE
    }
}
fn mola_amort() -> f32 {
    if comum::liquido::em_tudo() {
        comum::liquido::Tuning::SMOOTH.damping
    } else {
        SPRING_DAMPING
    }
}

/// Tahoe: mais redondos
fn widget_radius() -> f32 {
    if liquid::on() {
        26.0
    } else {
        RADIUS_SEQ
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    World,
    Weather,
    Clock,
    Calendar,
    Sun,
    /// relógio digital (pedido do Discord): a hora grande em números, com o dia embaixo
    Digital,
    /// fase da Lua (GitLab #17): calculada aqui, sem rede
    Moon,
    /// a nota mais recente do app Notas (só leitura de %APPDATA%\Shell\Notas)
    Notes,
    /// os próximos lembretes do app Lembretes (só leitura de %APPDATA%\Shell\lembretes.txt)
    Reminders,
    /// Tocando Agora: a capa, a música e os botões, como na Central de Controle
    Music,
}
// A hidden clock must not promote the next tick to a repaint of every widget.
fn widget_due(kind: Kind, pending: bool, all: bool, notes: bool, reminders: bool) -> bool {
    pending || all || matches!(kind, Kind::Clock | Kind::World)
        || (kind == Kind::Notes && notes) || (kind == Kind::Reminders && reminders)
}

#[test]
fn covered_widgets_catch_up_independently() {
    let mut draws = 0;
    for second in 0..60 {
        assert!(widget_due(Kind::Clock, true, false, false, false));
        if widget_due(Kind::Digital, false, second == 0, false, false) {
            draws += 1;
        }
    }
    assert_eq!(draws, 1);
    assert!(widget_due(Kind::Notes, false, false, true, false));
    assert!(widget_due(Kind::Notes, true, false, false, false));
    assert!(!widget_due(Kind::Notes, false, false, false, true));
}

struct Widget {
    kind: Kind,
    id: &'static str,
    name: &'static str,
    w: f32,
    h: f32,
    wnd: HWND,
    back: HWND,
    glass: bool,
    on: bool,
    pending_paint: bool,
    /// casa na grade (rc: coluna da borda direita, contando da direita)
    rc: i32,
    row: i32,
    s: ui::GpuSurface,
}
impl Widget {
    fn new(kind: Kind, id: &'static str, name: &'static str, w: f32, h: f32) -> Self {
        Widget { kind, id, name, w, h, wnd: HWND::default(), back: HWND::default(), glass: false, on: true, pending_paint: false, rc: -1, row: -1, s: ui::GpuSurface::default() }
    }
}
struct Move {
    w: usize,
    from: POINT,
    to: POINT,
    t0: f64,
    // posição atual em fração de pixel (usada enquanto se arrasta)
    px: f64,
    py: f64,
}
/// o widget puxado por um canto: qual canto e como ele estava ao começar
#[derive(Clone, Copy)]
struct Canto {
    esq: bool,
    topo: bool,
    tam: char,
    w: f32,
    h: f32,
    rc: i32,
    row: i32,
}
#[derive(Default)]
struct S {
    w: Vec<Widget>,
    /// dono invisível do menu de contexto (o menu precisa de um dono em primeiro plano)
    menu_owner: HWND,
    /// sombra da casa de destino ao arrastar
    ghost: HWND,
    /// janela que recebe os relógios e a chegada do tempo
    timer: HWND,
    dark: bool,
    weather_photos: SkyPhotos,
    weather_animation: Option<(usize, Instant)>,
    windows_reduce_motion: bool,
    placing: bool,
    last_minute: i32,
    drag: Option<usize>,
    drag_start: POINT,
    win_start: POINT,
    dragging: bool,
    /// arrastando por um canto: muda o tamanho em vez da casa
    canto: Option<Canto>,
    moves: Vec<Move>,
    ghost_s: ui::Surface,
    gx: f64,
    gy: f64,
    last_frame: f64,
    ghost_to: POINT,
    target_rc: i32,
    target_row: i32,
    /// a casa de cada widget quando o arraste começou (os empurrados voltam para ela se o arrastado sair de cima)
    casa_antes: Vec<(i32, i32)>,
    /// a casa embaixo do cursor ainda não aplicada: os outros só abrem espaço quando ele para nela um instante (casa,
    /// desde quando, onde estava o widget)
    casa_pendente: Option<((i32, i32), f64, POINT)>,
    /// Tahoe "Estilo de ícones e widgets" Transparente ou Tingido: o widget vira vidro claro e tudo por cima fica branco
    vidro_widgets: bool,
    last_work: RECT,
    last_place: String,
    /// as opções dos relógios na última pintura (cidades e formato)
    last_rel: String,
    musica: ilha::Tocando,
    /// modo foto: escala e a área de trabalho imaginada
    foto_k: f32,
    foto_work: RECT,
    /// hora de gravação da pasta das Notas e do lembretes.txt: mudou, os widgets deles pintam no próximo segundo
    mtime_notas: u64,
    mtime_lembretes: u64,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { last_minute: -1, target_rc: -1, target_row: -1, ..Default::default() })
}
// ---------------------------------------------------------------- tempo (Open-Meteo)
#[derive(Clone, Copy, Default)]
struct Hour {
    t: f64,
    temp: f32,
    code: i32,
    day: bool,
    /// chance de chuva em % (precipitation_probability); -1 = sem o dado (tempo.json antigo)
    chuva: i32,
}
#[derive(Clone)]
struct Weather {
    ok: bool,
    temp: f32,
    code: i32,
    day: bool,
    wind: f32,
    hi: f32,
    lo: f32,
    sunrise: [f64; 2],
    sunset: [f64; 2],
    utc_offset: i32,
    hours: Vec<Hour>,
}
impl Default for Weather {
    fn default() -> Self {
        Weather { ok: false, temp: 0.0, code: 0, day: true, wind: 0.0, hi: 0.0, lo: 0.0, sunrise: [0.0; 2], sunset: [0.0; 2], utc_offset: -3 * 3600, hours: Vec::new() }
    }
}
static WX: Mutex<Option<Weather>> = Mutex::new(None);
static FETCHING: AtomicBool = AtomicBool::new(false);
fn wx() -> Weather {
    WX.lock().unwrap().clone().unwrap_or_default()
}
/// cidade::Padrao: a do fuso do Windows (a mesma tabela do app Clima)
fn cidade_padrao() -> (String, String, String) {
    const T: [(&str, &str, &str, &str); 52] = [
        ("E. South America Standard Time", "Campinas", "-22.9056", "-47.0608"),
        ("SA Eastern Standard Time", "Fortaleza", "-3.7319", "-38.5267"),
        ("Bahia Standard Time", "Salvador", "-12.9777", "-38.5016"),
        ("Tocantins Standard Time", "Palmas", "-10.1844", "-48.3336"),
        ("SA Western Standard Time", "Manaus", "-3.1190", "-60.0217"),
        ("Central Brazilian Standard Time", "Cuiabá", "-15.6014", "-56.0979"),
        ("Argentina Standard Time", "Buenos Aires", "-34.6037", "-58.3816"),
        ("Pacific SA Standard Time", "Santiago", "-33.4489", "-70.6693"),
        ("SA Pacific Standard Time", "Bogotá", "4.7110", "-74.0721"),
        ("Venezuela Standard Time", "Caracas", "10.4806", "-66.9036"),
        ("Central Standard Time (Mexico)", "Ciudad de México", "19.4326", "-99.1332"),
        ("Eastern Standard Time", "New York", "40.7128", "-74.0060"),
        ("Central Standard Time", "Chicago", "41.8781", "-87.6298"),
        ("Mountain Standard Time", "Denver", "39.7392", "-104.9903"),
        ("US Mountain Standard Time", "Phoenix", "33.4484", "-112.0740"),
        ("Pacific Standard Time", "Los Angeles", "34.0522", "-118.2437"),
        ("Alaskan Standard Time", "Anchorage", "61.2181", "-149.9003"),
        ("Hawaiian Standard Time", "Honolulu", "21.3069", "-157.8583"),
        ("Atlantic Standard Time", "Halifax", "44.6488", "-63.5752"),
        ("GMT Standard Time", "London", "51.5072", "-0.1276"),
        ("Greenwich Standard Time", "Reykjavík", "64.1466", "-21.9426"),
        ("W. Europe Standard Time", "Berlin", "52.5200", "13.4050"),
        ("Romance Standard Time", "Paris", "48.8566", "2.3522"),
        ("Central Europe Standard Time", "Budapest", "47.4979", "19.0402"),
        ("Central European Standard Time", "Warszawa", "52.2297", "21.0122"),
        ("GTB Standard Time", "Athens", "37.9838", "23.7275"),
        ("FLE Standard Time", "Kyiv", "50.4501", "30.5234"),
        ("E. Europe Standard Time", "Chișinău", "47.0105", "28.8638"),
        ("Turkey Standard Time", "İstanbul", "41.0082", "28.9784"),
        ("Russian Standard Time", "Moscow", "55.7558", "37.6173"),
        ("Israel Standard Time", "Jerusalem", "31.7683", "35.2137"),
        ("Egypt Standard Time", "Cairo", "30.0444", "31.2357"),
        ("South Africa Standard Time", "Johannesburg", "-26.2041", "28.0473"),
        ("W. Central Africa Standard Time", "Lagos", "6.5244", "3.3792"),
        ("E. Africa Standard Time", "Nairobi", "-1.2921", "36.8219"),
        ("Arab Standard Time", "Riyadh", "24.7136", "46.6753"),
        ("Arabian Standard Time", "Dubai", "25.2048", "55.2708"),
        ("Iran Standard Time", "Tehran", "35.6892", "51.3890"),
        ("Pakistan Standard Time", "Karachi", "24.8607", "67.0011"),
        ("India Standard Time", "Mumbai", "19.0760", "72.8777"),
        ("Bangladesh Standard Time", "Dhaka", "23.8103", "90.4125"),
        ("SE Asia Standard Time", "Bangkok", "13.7563", "100.5018"),
        ("Singapore Standard Time", "Singapore", "1.3521", "103.8198"),
        ("China Standard Time", "Beijing", "39.9042", "116.4074"),
        ("Taipei Standard Time", "Taipei", "25.0330", "121.5654"),
        ("Korea Standard Time", "Seoul", "37.5665", "126.9780"),
        ("Tokyo Standard Time", "Tokyo", "35.6762", "139.6503"),
        ("W. Australia Standard Time", "Perth", "-31.9505", "115.8605"),
        ("AUS Eastern Standard Time", "Sydney", "-33.8688", "151.2093"),
        ("E. Australia Standard Time", "Brisbane", "-27.4698", "153.0251"),
        ("New Zealand Standard Time", "Auckland", "-36.8485", "174.7633"),
        ("UTC", "London", "51.5072", "-0.1276"),
    ];
    let mut d = DYNAMIC_TIME_ZONE_INFORMATION::default();
    let r = unsafe { GetDynamicTimeZoneInformation(&mut d) };
    if r != u32::MAX {
        let k = from_w(&d.TimeZoneKeyName);
        if let Some(t) = T.iter().find(|t| t.0 == k) {
            return (t.1.into(), t.2.into(), t.3.into());
        }
    }
    ("London".into(), "51.5072".into(), "-0.1276".into())
}
/// sem cidade: a do fuso do Windows
fn city() -> String {
    if crate::foto::exemplo() {
        return "Cupertino".into();
    }
    shell::setting("tempoCidade", &cidade_padrao().0)
}
/// Para a Siri (issue #38: ela não sabia nada do PC): o tempo de agora em uma frase, em inglês (o modelo responde no
/// idioma da pergunta), pela condição do código WMO do Open-Meteo; "" se ainda não chegou
/// a temperatura na unidade escolhida (Ajustes > Barra de menus > Temperatura; issues #247 e #264)
fn unidade_f() -> bool {
    comum::temperatura::fahrenheit(&shell::setting("temperatura", "auto"))
}
fn tf_(c: f32) -> f32 {
    comum::temperatura::mostra(c, unidade_f())
}
/// o tempo agora para o Início do painel da Ilha (temperatura na unidade escolhida, código WMO, dia, máxima, mínima);
/// None se o tempo ainda não chegou
pub fn clima_agora() -> Option<(f32, i32, bool, f32, f32, String)> {
    let w = wx();
    w.ok.then(|| (tf_(w.temp), w.code, w.day, tf_(w.hi), tf_(w.lo), city()))
}
/// uma hora da previsão no painel do Tempo da barra de menus
pub struct HoraPainel {
    /// "7PM" (12 h) ou "19:00" (24 h), pelo formato da hora escolhido
    pub rotulo: String,
    pub code: i32,
    pub dia: bool,
    pub temp: String,
    /// chance de chuva em %; 0 ou -1 = não mostra
    pub chuva: i32,
}
/// o painel do Tempo da barra de menus (barra_clima): o de agora e as próximas `n` horas, já na unidade e no idioma
pub struct TempoPainel {
    pub cidade: String,
    pub temp: String,
    pub code: i32,
    pub dia: bool,
    pub condicao: String,
    pub maxmin: String,
    /// tempestade agora ou nas próximas horas (WMO 95-99): o Open-Meteo não tem alertas, só isso vira a linha de aviso
    pub tempestade: bool,
    pub horas: Vec<HoraPainel>,
}
pub fn tempo_painel(n: usize) -> Option<TempoPainel> {
    let w = wx();
    if !w.ok {
        return None;
    }
    let deg = |v: f32| format!("{}°", tf_(v).round() as i64);
    let now = unix_now();
    let first = w.hours.iter().position(|hr| hr.t > now).unwrap_or(w.hours.len());
    let horas: Vec<HoraPainel> = w.hours[first..]
        .iter()
        .take(n)
        .map(|hr| {
            let hh = local_minute_of_day(hr.t, w.utc_offset) / 60;
            let rotulo = if shell::hora12() { format!("{}{}", if hh % 12 == 0 { 12 } else { hh % 12 }, if hh < 12 { "AM" } else { "PM" }) } else { format!("{hh:02}:00") };
            HoraPainel { rotulo, code: hr.code, dia: hr.day, temp: deg(hr.temp), chuva: hr.chuva }
        })
        .collect();
    let tempestade = w.code >= 95 || horas.iter().any(|h| h.code >= 95);
    let maxmin = tr("Máx.: %ld° Mín.: %ld°").replacen("%ld", &(tf_(w.hi).round() as i64).to_string(), 1).replacen("%ld", &(tf_(w.lo).round() as i64).to_string(), 1);
    Some(TempoPainel { cidade: city(), temp: deg(w.temp), code: w.code, dia: w.day, condicao: condition_of(w.code, w.day), maxmin, tempestade, horas })
}
/// o nome da condição (WMO) no idioma escolhido, como no widget
pub fn condicao_clima(code: i32, day: bool) -> String {
    condition_of(code, day)
}
/// modo foto da Ilha: um tempo de exemplo (nada é buscado nem gravado)
pub fn clima_exemplo(code: i32, dia: bool) {
    *WX.lock().unwrap() = Some(Weather { ok: true, temp: 23.0, code, day: dia, hi: 27.0, lo: 18.0, ..Default::default() });
}
pub fn resumo_tempo() -> String {
    let w = wx();
    if !w.ok {
        return String::new();
    }
    let c = w.code;
    let cond = if c == 0 {
        "clear sky"
    } else if c <= 2 {
        "partly cloudy"
    } else if c == 3 {
        "overcast"
    } else if c <= 48 {
        "fog"
    } else if c <= 57 {
        "drizzle"
    } else if c <= 67 {
        "rain"
    } else if c <= 77 {
        "snow"
    } else if c <= 82 {
        "rain showers"
    } else if c <= 86 {
        "snow showers"
    } else {
        "thunderstorm"
    };
    let u = if unidade_f() { "°F" } else { "°C" };
    format!("Weather now in {}: {:.0}{u}, {cond}; today's high {:.0}{u}, low {:.0}{u}.", city(), tf_(w.temp), tf_(w.hi), tf_(w.lo))
}
fn section(j: &str, key: &str) -> String {
    let Some(p) = j.find(&format!("\"{key}\":{{")) else { return String::new() };
    let Some(p) = j[p..].find('{').map(|x| x + p) else { return String::new() };
    let mut depth = 0;
    for (i, c) in j[p..].char_indices() {
        if c == '{' {
            depth += 1;
        } else if c == '}' {
            depth -= 1;
            if depth == 0 {
                return j[p..p + i + 1].to_string();
            }
        }
    }
    String::new()
}
fn parse_num(s: &str) -> (f64, usize) {
    let e = s.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e' || c == 'E')).unwrap_or(s.len());
    (s[..e].parse().unwrap_or(f64::NAN), e)
}
fn number(s: &str, key: &str) -> f64 {
    let Some(p) = s.find(&format!("\"{key}\":")) else { return f64::NAN };
    let r = s[p + key.len() + 3..].trim_start();
    if r.starts_with("null") {
        return f64::NAN;
    }
    parse_num(r).0
}
fn array(s: &str, key: &str) -> Vec<f64> {
    let mut v = Vec::new();
    let Some(p) = s.find(&format!("\"{key}\":[")) else { return v };
    let mut r = &s[s[p..].find('[').unwrap() + p + 1..];
    loop {
        r = r.trim_start_matches([' ', ',']);
        if r.is_empty() || r.starts_with(']') {
            break;
        }
        if let Some(x) = r.strip_prefix("null") {
            v.push(f64::NAN);
            r = x;
            continue;
        }
        let (n, e) = parse_num(r);
        if e == 0 {
            break;
        }
        v.push(n);
        r = &r[e..];
    }
    v
}
fn parse(j: &str) -> Option<Weather> {
    let (cur, hr, dl) = (section(j, "current"), section(j, "hourly"), section(j, "daily"));
    if cur.is_empty() || hr.is_empty() || dl.is_empty() {
        return None;
    }
    let mut w = Weather::default();
    let off = number(j, "utc_offset_seconds");
    if !off.is_nan() {
        w.utc_offset = off as i32;
    }
    w.temp = number(&cur, "temperature_2m") as f32;
    let code = number(&cur, "weather_code");
    w.code = if code.is_finite() { code as i32 } else { -1 };
    w.day = number(&cur, "is_day") > 0.5;
    w.wind = (number(&cur, "wind_speed_10m") as f32).max(0.0); // Older caches may omit wind speed.
    let (t, tp, c, d) = (array(&hr, "time"), array(&hr, "temperature_2m"), array(&hr, "weather_code"), array(&hr, "is_day"));
    let pp = array(&hr, "precipitation_probability");
    for i in 0..t.len().min(tp.len()).min(c.len()).min(d.len()) {
        let chuva = pp.get(i).filter(|v| !v.is_nan()).map(|v| v.round() as i32).unwrap_or(-1);
        w.hours.push(Hour { t: t[i], temp: tp[i] as f32, code: c[i] as i32, day: d[i] > 0.5, chuva });
    }
    let (mx, mn, sr, ss) = (array(&dl, "temperature_2m_max"), array(&dl, "temperature_2m_min"), array(&dl, "sunrise"), array(&dl, "sunset"));
    if mx.is_empty() || mn.is_empty() || sr.len() < 2 || ss.len() < 2 || w.temp.is_nan() {
        return None;
    }
    w.hi = mx[0] as f32;
    w.lo = mn[0] as f32;
    for i in 0..2 {
        w.sunrise[i] = sr[i];
        w.sunset[i] = ss[i];
    }
    w.ok = true;
    Some(w)
}
fn cache_path() -> String {
    format!("{}\\Shell\\tempo.json", std::env::var("APPDATA").unwrap_or_default())
}
fn fetch() {
    if FETCHING.swap(true, Ordering::SeqCst) {
        return;
    }
    let (_, dlat, dlon) = cidade_padrao();
    let (lat, lon) = (shell::setting("tempoLat", &dlat), shell::setting("tempoLon", &dlon));
    let timer = s().timer.0 as isize;
    std::thread::spawn(move || {
        let path = format!("/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,weather_code,is_day,wind_speed_10m&hourly=temperature_2m,weather_code,is_day,precipitation_probability&daily=temperature_2m_max,temperature_2m_min,sunrise,sunset&timezone=auto&forecast_days=3&timeformat=unixtime");
        let body = comum::rede::get("api.open-meteo.com", &path, "ShellProprio/1.0", 256 * 1024).unwrap_or_default();
        let txt = String::from_utf8_lossy(&body).to_string();
        match parse(&txt) {
            Some(w) => {
                log!("widgets: tempo atualizado ({:.1}°, código {})", w.temp, w.code);
                *WX.lock().unwrap() = Some(w);
                let _ = std::fs::write(cache_path(), &body);
                unsafe {
                    let _ = PostMessageW(HWND(timer as *mut _), WM_WX_READY, WPARAM(0), LPARAM(0));
                }
            }
            None => log!("widgets: não deu para buscar o tempo ({} bytes)", body.len()),
        }
        FETCHING.store(false, Ordering::SeqCst);
    });
}
/// --exemplo: um dia de sol em Cupertino (23°, máxima 26°, mínima 14°), sem ler o tempo.json
fn tempo_exemplo() -> Weather {
    let agora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    let off = -7 * 3600;
    let dia0 = ((agora + off as f64) / 86400.0).floor() * 86400.0 - off as f64;
    let hours = (0..48)
        .map(|i| {
            let t = (agora / 3600.0).floor() * 3600.0 + i as f64 * 3600.0;
            let hl = (((t + off as f64) / 3600.0).floor() as i64).rem_euclid(24) as f32;
            let temp = 20.0 + 6.0 * ((hl - 15.0) / 24.0 * std::f32::consts::TAU).cos();
            let day = (7.0..19.0).contains(&hl);
            Hour { t, temp, code: if day && i % 7 == 3 { 1 } else { 0 }, day, chuva: 0 }
        })
        .collect();
    Weather { ok: true, temp: 23.0, code: 0, day: true, hi: 26.0, lo: 14.0, sunrise: [dia0 + 6.6 * 3600.0, dia0 + 86400.0 + 6.6 * 3600.0], sunset: [dia0 + 19.4 * 3600.0, dia0 + 86400.0 + 19.4 * 3600.0], utc_offset: off, hours, ..Weather::default() }
}
fn load_cache() {
    if let Ok(b) = std::fs::read(cache_path()) {
        if let Some(w) = parse(&String::from_utf8_lossy(&b)) {
            *WX.lock().unwrap() = Some(w);
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Icon {
    Sun,
    Moon,
    Partly,
    PartlyNight,
    Cloud,
    Fog,
    Drizzle,
    Rain,
    Snow,
    Thunder,
}
fn icon_of(code: i32, day: bool) -> Icon {
    match code {
        0 => {
            if day {
                Icon::Sun
            } else {
                Icon::Moon
            }
        }
        1 | 2 => {
            if day {
                Icon::Partly
            } else {
                Icon::PartlyNight
            }
        }
        3 => Icon::Cloud,
        45 | 48 => Icon::Fog,
        51..=57 => Icon::Drizzle,
        61..=67 | 80..=82 => Icon::Rain,
        71..=77 | 85 | 86 => Icon::Snow,
        c if c >= 95 => Icon::Thunder,
        _ => Icon::Cloud,
    }
}
fn condition_of(code: i32, day: bool) -> String {
    tr(match code {
        0 => {
            if day {
                "Ensolarado"
            } else {
                "Céu Limpo"
            }
        }
        1 => {
            if day {
                "Predom. Ensolarado"
            } else {
                "Predom. Limpo"
            }
        }
        2 => "Parcialmente Nublado",
        3 => "Nublado",
        45 | 48 => "Neblina",
        51..=57 => "Garoa",
        65 | 82 => "Chuva Forte",
        66 | 67 => "Chuva Congelada",
        61..=63 | 80 | 81 => "Chuva",
        71..=77 | 85 | 86 => "Neve",
        c if c >= 95 => "Tempestades",
        _ => "Nublado",
    })
}
/// hora local da cidade do tempo, a partir de um instante unix
fn local_minute_of_day(t: f64, off: i32) -> i32 {
    let s = (t as i64 + off as i64).rem_euclid(86400);
    (s / 60) as i32
}
fn hour_min(t: f64, off: i32) -> String {
    // no formato escolhido em Central de Controle > Formato da hora (GitLab #14: os widgets ficavam em 24 h)
    let m = local_minute_of_day(t, off);
    let st = SYSTEMTIME { wHour: (m / 60) as u16, wMinute: (m % 60) as u16, ..Default::default() };
    shell::hora(&st, false, true)
}
fn unix_now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}
// ---------------------------------------------------------------- desenho
fn c(r: f32, g: f32, b: f32, a: f32) -> Cor {
    col(r, g, b, a)
}
const WHITE: Cor = Cor { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
const ORANGE: Cor = Cor { r: 1.0, g: 0.584, b: 0.0, a: 1.0 };
const RED: Cor = Cor { r: 1.0, g: 0.231, b: 0.188, a: 1.0 };

type Dc = ID2D1DeviceContext;
type Br = ID2D1SolidColorBrush;

#[allow(clippy::too_many_arguments)]
unsafe fn txt(dc: &Dc, br: &Br, s_: &str, size: f32, wgt: DWRITE_FONT_WEIGHT, al: DWRITE_TEXT_ALIGNMENT, r: RectF, cl: Cor, display: bool) {
    let fam = if display { "SF Pro Display".to_string() } else { ui::family() };
    let Some(tf) = cjk::format(ui::dw(), &fam, wgt, DWRITE_FONT_STYLE_NORMAL, size, "pt-br") else { return };
    let _ = comum::cjk::alinhar(&tf, al);
    let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    let _ = comum::cjk::quebrar(&tf, DWRITE_WORD_WRAPPING_NO_WRAP);
    br.SetColor(&cl);
    dc.DrawText(&w(s_), &tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
}
fn width(s_: &str, size: f32, wgt: DWRITE_FONT_WEIGHT) -> f32 {
    cjk::format(ui::dw(), &ui::family(), wgt, DWRITE_FONT_STYLE_NORMAL, size, "pt-br").map(|tf| ui::text_width(&tf, s_)).unwrap_or(0.0)
}
/// o texto que cabe em `max`, com reticências no fim
fn corta(s_: &str, size: f32, wgt: DWRITE_FONT_WEIGHT, max: f32) -> String {
    if width(s_, size, wgt) <= max {
        return s_.to_string();
    }
    let mut v: Vec<char> = s_.chars().take(80).collect();
    loop {
        let t = format!("{}…", v.iter().collect::<String>().trim_end());
        if v.pop().is_none() || width(&t, size, wgt) <= max {
            return t;
        }
    }
}
fn round_caps() -> Option<ID2D1StrokeStyle> {
    unsafe { ui::d2d().CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, ..Default::default() }, None).ok() }
}
fn combine(a: Option<ID2D1Geometry>, b: Option<ID2D1Geometry>, mode: D2D1_COMBINE_MODE) -> Option<ID2D1Geometry> {
    let (a, b) = (a?, b?);
    unsafe {
        let p = ui::d2d().CreatePathGeometry().ok()?;
        let sk = p.Open().ok()?;
        let _ = a.CombineWithGeometry(&b, mode, None, 0.25, &sk);
        let _ = sk.Close();
        p.cast().ok()
    }
}
fn circle(x: f32, y: f32, r: f32) -> Option<ID2D1Geometry> {
    unsafe { ui::d2d().CreateEllipseGeometry(&ell(pt(x, y), r, r)).ok().and_then(|e| e.cast().ok()) }
}
/// nuvem do SF Symbols: três bolhas sobre uma base arredondada (s = tamanho do símbolo)
fn cloud(cx: f32, cy: f32, s_: f32) -> Option<ID2D1Geometry> {
    let base: Option<ID2D1Geometry> = unsafe { ui::d2d().CreateRoundedRectangleGeometry(&rr(rf(cx - 0.40 * s_, cy + 0.02 * s_, cx + 0.44 * s_, cy + 0.25 * s_), 0.115 * s_, 0.115 * s_)).ok().and_then(|g| g.cast().ok()) };
    let g = combine(circle(cx - 0.19 * s_, cy + 0.05 * s_, 0.20 * s_), circle(cx + 0.04 * s_, cy - 0.06 * s_, 0.27 * s_), D2D1_COMBINE_MODE_UNION);
    let g = combine(g, circle(cx + 0.26 * s_, cy + 0.08 * s_, 0.17 * s_), D2D1_COMBINE_MODE_UNION);
    combine(g, base, D2D1_COMBINE_MODE_UNION)
}
fn moon(cx: f32, cy: f32, s_: f32) -> Option<ID2D1Geometry> {
    combine(circle(cx, cy, 0.32 * s_), circle(cx + 0.19 * s_, cy - 0.13 * s_, 0.27 * s_), D2D1_COMBINE_MODE_EXCLUDE)
}
unsafe fn sun(dc: &Dc, br: &Br, st: Option<&ID2D1StrokeStyle>, cx: f32, cy: f32, s_: f32, cl: Cor) {
    br.SetColor(&cl);
    dc.FillEllipse(&ell(pt(cx, cy), 0.2 * s_, 0.2 * s_), br);
    for i in 0..8 {
        let a = i as f32 * PI / 4.0;
        let (dx, dy) = (a.sin(), -a.cos());
        dc.DrawLine(pt(cx + dx * 0.31 * s_, cy + dy * 0.31 * s_), pt(cx + dx * 0.44 * s_, cy + dy * 0.44 * s_), br, 0.075 * s_, st);
    }
}
unsafe fn poly(pts: &[Ponto]) -> Option<ID2D1PathGeometry> {
    let p = ui::d2d().CreatePathGeometry().ok()?;
    let sk = p.Open().ok()?;
    sk.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
    sk.AddLines(&pts[1..]);
    sk.EndFigure(D2D1_FIGURE_END_CLOSED);
    let _ = sk.Close();
    Some(p)
}
/// símbolos do tempo no estilo multicolorido do SF Symbols (mono: tudo branco, para o vidro do modo escuro)
unsafe fn draw_icon(dc: &Dc, br: &Br, ic: Icon, cx: f32, cy: f32, s_: f32, mono: bool) {
    draw_icon_ink(dc, br, ic, cx, cy, s_, mono, WHITE);
}
/// o tempo na barra de menus (barra_clima): o mesmo desenho, monocromático na cor do texto da barra
pub unsafe fn icone_clima(dc: &Dc, br: &Br, code: i32, day: bool, cx: f32, cy: f32, s_: f32, ink: Cor) {
    let antes = br.GetColor();
    draw_icon_ink(dc, br, icon_of(code, day), cx, cy, s_, true, ink);
    br.SetColor(&antes);
}
/// o painel do Tempo da barra de menus: o desenho colorido (sol amarelo, gotas azuis), com as nuvens na cor do texto
pub unsafe fn icone_clima_cor(dc: &Dc, br: &Br, code: i32, day: bool, cx: f32, cy: f32, s_: f32, ink: Cor) {
    let antes = br.GetColor();
    draw_icon_ink(dc, br, icon_of(code, day), cx, cy, s_, false, ink);
    br.SetColor(&antes);
}
/// `ink`: a cor do que é branco no desenho (branco nos widgets; a cor do texto na barra de menus, com `mono`)
#[allow(clippy::too_many_arguments)]
unsafe fn draw_icon_ink(dc: &Dc, br: &Br, ic: Icon, cx: f32, cy: f32, s_: f32, mono: bool, ink: Cor) {
    let st = round_caps();
    let st = st.as_ref();
    let yellow = if mono { ink } else { c(1.0, 0.84, 0.04, 1.0) };
    let drop = if mono { ink } else { c(0.39, 0.78, 1.0, 1.0) };
    let fill = |g: Option<ID2D1Geometry>, cl: Cor| {
        if let Some(g) = g {
            br.SetColor(&cl);
            dc.FillGeometry(&g, br, None);
        }
    };
    let ccy = cy - 0.12 * s_; // nuvem mais alta quando tem algo caindo embaixo
    match ic {
        Icon::Sun => sun(dc, br, st, cx, cy, s_, yellow),
        Icon::Moon => fill(moon(cx, cy, s_), ink),
        Icon::Partly => {
            sun(dc, br, st, cx - 0.14 * s_, cy - 0.14 * s_, 0.78 * s_, yellow);
            fill(cloud(cx + 0.08 * s_, cy + 0.06 * s_, 0.82 * s_), ink);
        }
        Icon::PartlyNight => {
            fill(moon(cx - 0.14 * s_, cy - 0.16 * s_, 0.72 * s_), ink);
            fill(cloud(cx + 0.08 * s_, cy + 0.06 * s_, 0.82 * s_), ink);
        }
        Icon::Cloud => fill(cloud(cx, cy, s_), ink),
        Icon::Fog => {
            fill(cloud(cx, cy - 0.1 * s_, 0.88 * s_), ink);
            br.SetColor(&if mono { ink } else { c(1.0, 1.0, 1.0, 0.85) });
            dc.DrawLine(pt(cx - 0.36 * s_, cy + 0.28 * s_), pt(cx + 0.36 * s_, cy + 0.28 * s_), br, 0.07 * s_, st);
            dc.DrawLine(pt(cx - 0.26 * s_, cy + 0.40 * s_), pt(cx + 0.30 * s_, cy + 0.40 * s_), br, 0.07 * s_, st);
        }
        Icon::Drizzle | Icon::Rain | Icon::Snow | Icon::Thunder => {
            fill(cloud(cx, ccy, 0.92 * s_), ink);
            br.SetColor(&if ic == Icon::Snow { ink } else { drop });
            if ic == Icon::Thunder {
                let pts = [pt(cx + 0.02 * s_, cy + 0.12 * s_), pt(cx - 0.12 * s_, cy + 0.33 * s_), pt(cx - 0.01 * s_, cy + 0.33 * s_), pt(cx - 0.06 * s_, cy + 0.50 * s_), pt(cx + 0.12 * s_, cy + 0.26 * s_), pt(cx + 0.01 * s_, cy + 0.26 * s_)];
                if let Some(p) = poly(&pts) {
                    br.SetColor(&yellow);
                    dc.FillGeometry(&p, br, None);
                }
                return;
            }
            for i in -1..=1 {
                let (x, y) = (cx + i as f32 * 0.19 * s_, cy + 0.22 * s_);
                match ic {
                    Icon::Rain => dc.DrawLine(pt(x + 0.04 * s_, y), pt(x - 0.04 * s_, y + 0.2 * s_), br, 0.075 * s_, st),
                    Icon::Drizzle => {
                        dc.FillEllipse(&ell(pt(x, y + 0.06 * s_), 0.045 * s_, 0.045 * s_), br);
                        dc.FillEllipse(&ell(pt(x - 0.04 * s_, y + 0.2 * s_), 0.045 * s_, 0.045 * s_), br);
                    }
                    _ => dc.FillEllipse(&ell(pt(x, y + 0.12 * s_ + if i == 0 { 0.06 * s_ } else { 0.0 }), 0.06 * s_, 0.06 * s_), br),
                }
            }
        }
    }
}
unsafe fn gradient(dc: &Dc, y0: f32, y1: f32, a: Cor, b: Cor) -> Option<ID2D1LinearGradientBrush> {
    let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: a }, D2D1_GRADIENT_STOP { position: 1.0, color: b }];
    let rt: ID2D1RenderTarget = dc.cast().ok()?;
    let sc = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
    dc.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: pt(0.0, y0), endPoint: pt(0.0, y1) }, None, &sc).ok()
}
/// Draw the Weather app's sky within the widget's rounded corners.
unsafe fn weather_background(dc: &Dc, photos: &mut SkyPhotos, area: RectF, wx: &Weather, seconds: f32, opacity: f32) {
    let Ok(target) = dc.cast::<ID2D1RenderTarget>() else { return };
    let radius = widget_radius();
    let Ok(shape) = ui::d2d().CreateRoundedRectangleGeometry(&rr(area, radius, radius)) else { return };
    let Ok(mask) = shape.cast::<ID2D1Geometry>() else { return };
    let layer = D2D1_LAYER_PARAMETERS {
        contentBounds: area,
        geometricMask: std::mem::ManuallyDrop::new(Some(mask)),
        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        maskTransform: mat::ident(),
        opacity,
        opacityBrush: std::mem::ManuallyDrop::new(None),
        layerOptions: D2D1_LAYER_OPTIONS_NONE,
    };
    target.PushLayer(&layer, None);
    drop(std::mem::ManuallyDrop::into_inner(layer.geometricMask));
    let sky = if wx.ok { Sky::from_code(wx.code) } else { Sky::Unknown };
    photos.draw(&target, area, sky, wx.day, seconds, wx.wind);
    target.PopLayer();
}
/// mostrador analógico (relógio e relógio mundial)
#[allow(clippy::too_many_arguments)]
unsafe fn face(dc: &Dc, br: &Br, st: Option<&ID2D1StrokeStyle>, cx: f32, cy: f32, r: f32, mut fc: Cor, mut ink: Cor, num_size: f32, ticks: bool, t: &SYSTEMTIME, cidade: &str) {
    if s().vidro_widgets {
        fc = c(1.0, 1.0, 1.0, 0.14);
        ink = WHITE;
    }
    br.SetColor(&fc);
    dc.FillEllipse(&ell(pt(cx, cy), r, r), br);
    if ticks {
        let mut tc = ink;
        tc.a *= 0.35;
        br.SetColor(&tc);
        for i in 0..60 {
            if i % 5 == 0 {
                continue;
            }
            let a = i as f32 * PI / 30.0;
            let (dx, dy) = (a.sin(), -a.cos());
            dc.DrawLine(pt(cx + dx * r * 0.93, cy + dy * r * 0.93), pt(cx + dx * r * 0.97, cy + dy * r * 0.97), br, (r * 0.012).max(0.8), None);
        }
    }
    let nr = r * if ticks { 0.79 } else { 0.74 };
    for i in 1..=12 {
        let a = i as f32 * PI / 6.0;
        let (x, y) = (cx + a.sin() * nr, cy - a.cos() * nr);
        txt(dc, br, &i.to_string(), num_size, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, rf(x - num_size, y - num_size * 0.75, x + num_size, y + num_size * 0.75), ink, false);
    }
    if !cidade.is_empty() {
        // a cidade escolhida, embaixo do centro (os ponteiros passam por cima)
        let (sz, mut cl) = (r * 0.135, ink);
        cl.a *= 0.6;
        txt(dc, br, &corta(cidade, sz, DWRITE_FONT_WEIGHT_SEMI_BOLD, r * 1.0), sz, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, rf(cx - r * 0.6, cy + r * 0.28, cx + r * 0.6, cy + r * 0.48), cl, false);
    }
    let sec = t.wSecond as f32 + t.wMilliseconds as f32 / 1000.0;
    let mn = t.wMinute as f32 + sec / 60.0;
    let hr = (t.wHour % 12) as f32 + mn / 60.0;
    let hand = |frac: f32, from: f32, to: f32, width: f32| {
        let a = frac * 2.0 * PI;
        let (dx, dy) = (a.sin(), -a.cos());
        dc.DrawLine(pt(cx + dx * from, cy + dy * from), pt(cx + dx * to, cy + dy * to), br, width, st);
    };
    br.SetColor(&ink);
    hand(hr / 12.0, 0.0, r * 0.14, (r * 0.028).max(1.2));
    hand(hr / 12.0, r * 0.14, r * 0.50, r * 0.075);
    hand(mn / 60.0, 0.0, r * 0.14, (r * 0.028).max(1.2));
    hand(mn / 60.0, r * 0.14, r * 0.84, r * 0.075);
    dc.FillEllipse(&ell(pt(cx, cy), r * 0.06, r * 0.06), br);
    br.SetColor(&ORANGE);
    hand(sec / 60.0, -r * 0.16, r * 0.90, (r * 0.018).max(1.0));
    dc.FillEllipse(&ell(pt(cx, cy), r * 0.045, r * 0.045), br);
    br.SetColor(&fc);
    dc.FillEllipse(&ell(pt(cx, cy), r * 0.017, r * 0.017), br);
}
// ---------------------------------------------------------------- relógio mundial
struct CityTz {
    name: String,
    tz: String,
}
const CIDADES_PADRAO: &str = "Cupertino|Pacific Standard Time;Tóquio|Tokyo Standard Time;Sydney|AUS Eastern Standard Time;Paris|Romance Standard Time";
/// "Nome|fuso;Nome|fuso": até 4; sem nenhuma, as do padrão
fn le_cidades(s_: &str) -> Vec<CityTz> {
    let v: Vec<CityTz> = s_.split(';').filter_map(|it| it.split_once('|').map(|(n, t)| CityTz { name: n.into(), tz: t.into() })).take(4).collect();
    if v.is_empty() && s_ != CIDADES_PADRAO {
        return le_cidades(CIDADES_PADRAO);
    }
    v
}
/// quem grava é o app Relógio, quando a lista de cidades dele muda
fn cities() -> Vec<CityTz> {
    le_cidades(&shell::setting("relogioCidades", CIDADES_PADRAO))
}
/// a hora do Relógio e do Relógio Digital e o nome da cidade escolhida no menu (widget.<id>.cidade=Nome|fuso); sem
/// cidade, a hora do PC e o nome vazio
pub(crate) fn hora_do_widget(id: &str) -> (SYSTEMTIME, String) {
    let (utc, local) = unsafe { (GetSystemTime(), GetLocalTime()) };
    let v = shell::setting(&format!("widget.{id}.cidade"), "");
    match v.split_once('|').and_then(|(n, tz)| Some((n, time_in(tz, &utc)?))) {
        Some((n, mut t)) => {
            t.wMilliseconds = local.wMilliseconds;
            (t, tr(n))
        }
        None => (local, String::new()),
    }
}
/// o menu "Cidade": a hora do PC, as do Relógio Mundial e as da lista do app Relógio por região. Os ids seguem `vals`
fn menu_cidade(id: &str, vals: &mut Vec<String>) -> ctxmenu::Item {
    let atual = shell::setting(&format!("widget.{id}.cidade"), "");
    let mut item = |nome: &str, v: String| {
        let it = ctxmenu::Item { label: tr(nome), id: ID_CIDADE + vals.len() as i32, checked: v == atual, ..Default::default() };
        vals.push(v);
        it
    };
    let mut sub = vec![item("Hora do PC", String::new()), ctxmenu::Item::sep()];
    for cz in cities() {
        sub.push(item(&cz.name, format!("{}|{}", cz.name, cz.tz)));
    }
    sub.push(ctxmenu::Item::sep());
    // as posições em cidades::CIDADES (a ordem dela não muda)
    let regioes: [(&str, Vec<usize>); 4] = [("Américas", (0..4).chain(21..30).collect()), ("Europa", (4..13).collect()), ("Ásia e Oceania", (13..21).collect()), ("África", (30..33).collect())];
    for (nome, ids) in regioes {
        let itens = ids.iter().filter_map(|&k| cidades::CIDADES.get(k)).map(|(n, tz)| item(n, format!("{n}|{tz}"))).collect();
        sub.push(ctxmenu::Item { label: tr(nome), sub: itens, ..Default::default() });
    }
    sub.push(item("UTC", "UTC|UTC".into()));
    ctxmenu::Item { label: tr("Cidade"), sub, ..Default::default() }
}
const ID_CIDADE: i32 = 100;
static TZ_CACHE: Mutex<Vec<(String, DYNAMIC_TIME_ZONE_INFORMATION)>> = Mutex::new(Vec::new());
fn time_in(key: &str, utc: &SYSTEMTIME) -> Option<SYSTEMTIME> {
    let mut cache = TZ_CACHE.lock().unwrap();
    let d = match cache.iter().find(|x| x.0 == key) {
        Some(x) => x.1,
        None => {
            let mut found = None;
            let mut i = 0u32;
            loop {
                let mut d = DYNAMIC_TIME_ZONE_INFORMATION::default();
                if unsafe { EnumDynamicTimeZoneInformation(i, &mut d) } != 0 {
                    break;
                }
                if from_w(&d.TimeZoneKeyName).eq_ignore_ascii_case(key) {
                    found = Some(d);
                    break;
                }
                i += 1;
            }
            let d = found?;
            cache.push((key.to_string(), d));
            d
        }
    };
    let mut out = SYSTEMTIME::default();
    unsafe { SystemTimeToTzSpecificLocalTimeEx(Some(&d), utc, &mut out) }.ok().map(|_| out)
}
fn minutes(t: &SYSTEMTIME) -> i64 {
    let mut f = FILETIME::default();
    unsafe {
        let _ = SystemTimeToFileTime(t, &mut f);
    }
    ((((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64) / 600_000_000) as i64
}
/// uma cidade: o mostrador, o nome e, embaixo, "Hoje"/"Amanhã" e a diferença de horas (numa linha só se `junto`)
#[allow(clippy::too_many_arguments)]
unsafe fn world_one(dc: &Dc, br: &Br, st: Option<&ID2D1StrokeStyle>, cy_: &CityTz, utc: &SYSTEMTIME, local: &SYSTEMTIME, cx: f32, cy: f32, r: f32, colw: f32, dark: bool, junto: bool) {
    let Some(mut t) = time_in(&cy_.tz, utc) else { return };
    t.wMilliseconds = local.wMilliseconds;
    let night = t.wHour < 6 || t.wHour >= 18;
    let (fc, ink) = if dark {
        (if night { c(0.0, 0.0, 0.0, 0.30) } else { c(1.0, 1.0, 1.0, 0.88) }, if night { WHITE } else { c(0.0, 0.0, 0.0, 1.0) })
    } else {
        (if night { c(0.23, 0.23, 0.24, 1.0) } else { WHITE }, if night { WHITE } else { c(0.0, 0.0, 0.0, 1.0) })
    };
    face(dc, br, st, cx, cy, r, fc, ink, r * 0.26, false, &t, "");
    let y = cy + r + 6.0;
    txt(dc, br, &tr(&cy_.name), 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, rf(cx - colw / 2.0, y, cx + colw / 2.0, y + 18.0), WHITE, false);
    let diff = minutes(&t) - minutes(local);
    let k = |x: &SYSTEMTIME| x.wYear as i32 * 10000 + x.wMonth as i32 * 100 + x.wDay as i32;
    let day_diff = (k(&t) > k(local)) as i32 - (k(&t) < k(local)) as i32;
    let sub = c(1.0, 1.0, 1.0, 0.55);
    let dia = tr(if day_diff > 0 {
        "Amanhã"
    } else if day_diff < 0 {
        "Ontem"
    } else {
        "Hoje"
    });
    let ad = diff.abs();
    let sinal = if diff < 0 { "−" } else { "+" };
    let b = if ad % 60 != 0 { format!("{sinal}{}:{:02} H", ad / 60, ad % 60) } else { format!("{sinal}{} H", ad / 60) };
    if junto {
        txt(dc, br, &format!("{dia}, {b}"), 10.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER, rf(cx - colw / 2.0, y + 18.0, cx + colw / 2.0, y + 33.0), sub, false);
    } else {
        txt(dc, br, &dia, 10.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER, rf(cx - colw / 2.0, y + 18.0, cx + colw / 2.0, y + 33.0), sub, false);
        txt(dc, br, &b, 10.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER, rf(cx - colw / 2.0, y + 32.0, cx + colw / 2.0, y + 47.0), sub, false);
    }
}
/// pequeno: a primeira cidade grande; médio: as quatro numa fileira; grande: as quatro em 2 × 2
unsafe fn paint_world(dc: &Dc, br: &Br, st: Option<&ID2D1StrokeStyle>, w_: f32, h: f32, dark: bool) {
    if !dark {
        br.SetColor(&c(0.11, 0.11, 0.118, 1.0));
        dc.FillRoundedRectangle(&rr(rf(0.0, 0.0, w_, h), widget_radius(), widget_radius()), br);
    }
    let (utc, local) = (GetSystemTime(), GetLocalTime());
    let cs = cities();
    if cs.is_empty() {
        return;
    }
    if w_ < SMALL + 1.0 {
        world_one(dc, br, st, &cs[0], &utc, &local, w_ / 2.0, 64.0, 46.0, w_, dark, true);
        return;
    }
    if h > SMALL + 1.0 {
        for (i, cz) in cs.iter().enumerate().take(4) {
            let (cx, cy) = (w_ / 4.0 + (i % 2) as f32 * w_ / 2.0, 72.0 + (i / 2) as f32 * (h / 2.0));
            world_one(dc, br, st, cz, &utc, &local, cx, cy, 50.0, w_ / 2.0, dark, true);
        }
        return;
    }
    let colw = w_ / 4.0;
    for (i, cz) in cs.iter().enumerate() {
        world_one(dc, br, st, cz, &utc, &local, colw * (i as f32 + 0.5), 60.0, 33.0, colw, dark, false);
    }
}
// ---------------------------------------------------------------- tempo
unsafe fn paint_weather(dc: &Dc, br: &Br, w_: f32, h: f32, dark: bool, wx: &Weather) {
    let city = city();
    let deg = |v: f32| format!("{}°", tf_(v).round() as i64);
    let temp = if wx.ok { deg(wx.temp) } else { "--°".to_string() };
    let maxmin = || tr("Máx.: %ld° Mín.: %ld°").replacen("%ld", &(tf_(wx.hi).round() as i64).to_string(), 1).replacen("%ld", &(tf_(wx.lo).round() as i64).to_string(), 1);
    if w_ < SMALL + 1.0 {
        // pequeno: a cidade, a temperatura grande e, embaixo, o ícone, a condição e a máxima/mínima
        dc.PushAxisAlignedClip(&rf(0.0, 0.0, w_ - 12.0, h), D2D1_ANTIALIAS_MODE_ALIASED);
        txt(dc, br, &city, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, rf(16.0, 12.0, 400.0, 30.0), WHITE, false);
        dc.PopAxisAlignedClip();
        txt(dc, br, &temp, 40.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, rf(13.0, 30.0, w_, 80.0), WHITE, true);
        if !wx.ok {
            return;
        }
        draw_icon(dc, br, icon_of(wx.code, wx.day), 27.0, 104.0, 18.0, dark);
        txt(dc, br, &condition_of(wx.code, wx.day), 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, rf(16.0, 118.0, w_ - 10.0, 136.0), WHITE, false);
        txt(dc, br, &maxmin(), 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, rf(16.0, 136.0, w_ - 10.0, 154.0), WHITE, false);
        return;
    }
    txt(dc, br, &city, 15.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, rf(17.0, 12.0, 250.0, 32.0), WHITE, false);
    {
        // seta de localização (location.fill)
        let (x, y) = (17.0 + width(&city, 15.0, DWRITE_FONT_WEIGHT_SEMI_BOLD) + 5.0, 22.0);
        if let Some(p) = poly(&[pt(x + 9.0, y - 5.0), pt(x + 5.0, y + 5.0), pt(x + 4.0, y + 1.0), pt(x, y)]) {
            br.SetColor(&WHITE);
            dc.FillGeometry(&p, br, None);
        }
    }
    txt(dc, br, &temp, 44.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, rf(14.0, 32.0, 200.0, 86.0), WHITE, true);
    if !wx.ok {
        txt(dc, br, &tr("Buscando o tempo…"), 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, rf(0.0, 110.0, w_, 140.0), c(1.0, 1.0, 1.0, 0.7), false);
        return;
    }
    draw_icon(dc, br, icon_of(wx.code, wx.day), w_ - 26.0, 24.0, 22.0, dark);
    txt(dc, br, &condition_of(wx.code, wx.day), 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING, rf(120.0, 38.0, w_ - 17.0, 56.0), WHITE, false);
    txt(dc, br, &maxmin(), 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING, rf(120.0, 57.0, w_ - 17.0, 75.0), WHITE, false);
    // próximas horas: 6 no médio, 18 (três fileiras) no grande
    let now = unix_now();
    let first = wx.hours.iter().position(|hr| hr.t > now).unwrap_or(wx.hours.len());
    let pitch = (w_ - 34.0) / 6.0;
    let fileiras = if h > SMALL + 1.0 { 3 } else { 1 };
    for f in 0..fileiras {
        let dy = f as f32 * 86.0;
        if f > 0 {
            br.SetColor(&c(1.0, 1.0, 1.0, 0.18));
            dc.DrawLine(pt(17.0, 86.0 + dy), pt(w_ - 17.0, 86.0 + dy), br, 1.0, None);
        }
        for i in 0..6 {
            let Some(hr) = wx.hours.get(first + f * 6 + i) else { break };
            let cx = 17.0 + pitch * (i as f32 + 0.5);
            // a hora como no widget do Mac: "14" (24 h) ou "2 PM" (12 h), sem o "h"
            let hh = local_minute_of_day(hr.t, wx.utc_offset) / 60;
            let rotulo = if crate::shell::hora12() { format!("{} {}", if hh % 12 == 0 { 12 } else { hh % 12 }, if hh < 12 { "AM" } else { "PM" }) } else { format!("{hh:02}") };
            txt(dc, br, &rotulo, 11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, rf(cx - 30.0, 92.0 + dy, cx + 30.0, 108.0 + dy), c(1.0, 1.0, 1.0, 0.75), false);
            draw_icon(dc, br, icon_of(hr.code, hr.day), cx, 125.0 + dy, 21.0, dark);
            txt(dc, br, &deg(hr.temp), 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, rf(cx - 30.0, 144.0 + dy, cx + 30.0, 162.0 + dy), WHITE, false);
        }
    }
}
// ---------------------------------------------------------------- relógio
/// pequeno: o mostrador; grande: o mostrador maior; médio: o mostrador à esquerda e a hora e a data à direita
/// o relógio no jeito do Mac: mostrador índigo de cantos redondos, 12 marcas claras, ponteiros claros e grossos e o
/// pino no centro; sem números e sem ponteiro de segundos. No vidro o mostrador fica translúcido e a tinta, branca
unsafe fn face_mac(dc: &Dc, br: &Br, st: Option<&ID2D1StrokeStyle>, area: RectF, t: &SYSTEMTIME, cidade: &str) {
    let (cx, cy) = ((area.left + area.right) / 2.0, (area.top + area.bottom) / 2.0);
    let r = (area.right - area.left).min(area.bottom - area.top) / 2.0;
    // vidro (Transparente/Tingido, ou Tahoe): sem fill próprio, o vidro de trás (blur + tinta) aparece como nos outros
    // widgets; só um reflexo claro e leve por cima. Fora do vidro, o mostrador é índigo sólido
    let vidro = s().vidro_widgets || liquid::on();
    let (fundo, ink) = if vidro { (c(0.0, 0.0, 0.0, 0.0), WHITE) } else { (c(0.16, 0.15, 0.36, 1.0), c(0.95, 0.95, 0.97, 1.0)) };
    let pino = c(0.16, 0.15, 0.36, 1.0);
    if vidro {
        if let Some(brilho) = gradient(dc, area.top, area.bottom, c(1.0, 1.0, 1.0, 0.10), c(1.0, 1.0, 1.0, 0.0)) {
            dc.FillRoundedRectangle(&rr(area, widget_radius(), widget_radius()), &brilho);
        }
    } else {
        br.SetColor(&fundo);
        dc.FillRoundedRectangle(&rr(area, widget_radius(), widget_radius()), br);
    }
    br.SetColor(&ink);
    for i in 0..12 {
        let a = i as f32 * PI / 6.0;
        let (dx, dy) = (a.sin(), -a.cos());
        dc.DrawLine(pt(cx + dx * r * 0.80, cy + dy * r * 0.80), pt(cx + dx * r * 0.92, cy + dy * r * 0.92), br, (r * 0.07).max(1.5), st);
    }
    if !cidade.is_empty() {
        // a cidade escolhida, embaixo do centro (os ponteiros passam por cima)
        let (sz, mut cl) = (r * 0.135, ink);
        cl.a *= 0.6;
        txt(dc, br, &corta(cidade, sz, DWRITE_FONT_WEIGHT_SEMI_BOLD, r * 1.0), sz, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, rf(cx - r * 0.6, cy + r * 0.28, cx + r * 0.6, cy + r * 0.48), cl, false);
    }
    let sec = t.wSecond as f32 + t.wMilliseconds as f32 / 1000.0;
    let mn = t.wMinute as f32 + sec / 60.0;
    let hr = (t.wHour % 12) as f32 + mn / 60.0;
    let hand = |frac: f32, len: f32, wd: f32| {
        let a = frac * 2.0 * PI;
        let (dx, dy) = (a.sin(), -a.cos());
        dc.DrawLine(pt(cx, cy), pt(cx + dx * len, cy + dy * len), br, wd, st);
    };
    br.SetColor(&ink);
    hand(hr / 12.0, r * 0.52, r * 0.13);
    hand(mn / 60.0, r * 0.80, r * 0.10);
    dc.FillEllipse(&ell(pt(cx, cy), r * 0.09, r * 0.09), br);
    br.SetColor(&pino);
    dc.FillEllipse(&ell(pt(cx, cy), r * 0.035, r * 0.035), br);
}
unsafe fn paint_clock(dc: &Dc, br: &Br, st: Option<&ID2D1StrokeStyle>, w_: f32, h: f32, dark: bool) {
    let (t, cidade) = hora_do_widget("relogio");
    // Sequoia: o mostrador redondo de antes (números, marcas e ponteiro de segundos); o novo, índigo, fica nos outros temas
    if !liquid::on() && !liquid::leopard() {
        let (fc, ink) = if dark { (c(0.07, 0.07, 0.08, 0.92), WHITE) } else { (WHITE, c(0.0, 0.0, 0.0, 1.0)) };
        if h > SMALL + 1.0 {
            face(dc, br, st, w_ / 2.0, h / 2.0, 160.0, fc, ink, 40.0, true, &t, &cidade);
            return;
        }
        if w_ < SMALL + 1.0 {
            face(dc, br, st, w_ / 2.0, h / 2.0, 75.0, fc, ink, 20.0, true, &t, &cidade);
            return;
        }
        face(dc, br, st, h / 2.0, h / 2.0, 75.0, fc, ink, 20.0, true, &t, &cidade);
    } else {
        if h > SMALL + 1.0 || w_ < SMALL + 1.0 {
            face_mac(dc, br, st, rf(0.0, 0.0, w_, h), &t, &cidade);
            return;
        }
        face_mac(dc, br, st, rf(0.0, 0.0, h, h), &t, &cidade);
    }
    let (tx, sub) = if dark { (WHITE, c(1.0, 1.0, 1.0, 0.6)) } else { (c(0.0, 0.0, 0.0, 0.85), c(0.0, 0.0, 0.0, 0.5)) };
    txt(dc, br, &shell::hora(&t, false, false), 44.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, rf(h + 4.0, 42.0, w_ - 12.0, 96.0), tx, true);
    txt(dc, br, &idioma::cap(&idioma::day_name(t.wDayOfWeek as i32, 0)), 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, rf(h + 6.0, 98.0, w_ - 12.0, 116.0), sub, false);
    txt(dc, br, &idioma::date(&t, 1), 13.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_LEADING, rf(h + 6.0, 116.0, w_ - 12.0, 134.0), sub, false);
}
// ---------------------------------------------------------------- relógio digital
/// a hora em números grandes (formato da barra de menus, ou o do menu do widget: widget.digital.formato), o dia da semana e a data embaixo; no
/// pequeno tudo centralizado, no médio a hora à esquerda e o dia à direita, no grande a hora bem maior
unsafe fn paint_digital(dc: &Dc, br: &Br, w_: f32, h: f32, dark: bool) {
    let (t, cidade) = hora_do_widget("digital");
    let (ink, sub) = if dark { (WHITE, c(1.0, 1.0, 1.0, 0.6)) } else { (c(0.0, 0.0, 0.0, 0.88), c(0.0, 0.0, 0.0, 0.5)) };
    let h12 = match shell::setting("widget.digital.formato", "").as_str() {
        "12" => true,
        "24" => false,
        _ => shell::hora12(),
    };
    let hm = hora_em(&t, false, false, h12);
    let ampm = if h12 { hora_em(&t, false, true, true).trim_start_matches(&hm).trim().to_string() } else { String::new() };
    let dia = idioma::cap(&idioma::day_name(t.wDayOfWeek as i32, 0));
    let data = idioma::date(&t, 1);
    // com uma cidade escolhida: o nome dela na primeira linha e o dia na segunda
    let (dia, data) = if cidade.is_empty() { (dia, data) } else { (corta(&cidade, if h > SMALL + 1.0 { 22.0 } else { 14.0 }, DWRITE_FONT_WEIGHT_SEMI_BOLD, w_ - 20.0), dia) };
    let center = DWRITE_TEXT_ALIGNMENT_CENTER;
    if h > SMALL + 1.0 {
        txt(dc, br, &hm, 120.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, center, rf(0.0, h / 2.0 - 100.0, w_, h / 2.0 + 40.0), ink, true);
        if !ampm.is_empty() {
            txt(dc, br, &ampm, 26.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, center, rf(0.0, h / 2.0 + 34.0, w_, h / 2.0 + 66.0), sub, false);
        }
        txt(dc, br, &dia, 22.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, center, rf(0.0, h - 98.0, w_, h - 70.0), sub, false);
        txt(dc, br, &data, 20.0, DWRITE_FONT_WEIGHT_MEDIUM, center, rf(0.0, h - 70.0, w_, h - 44.0), sub, false);
        return;
    }
    if w_ > SMALL + 1.0 {
        let left = DWRITE_TEXT_ALIGNMENT_LEADING;
        txt(dc, br, &hm, 76.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, left, rf(22.0, 22.0, w_ - 12.0, 120.0), ink, true);
        let linha = if ampm.is_empty() { format!("{dia}, {data}") } else { format!("{ampm} · {dia}, {data}") };
        txt(dc, br, &linha, 15.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, left, rf(26.0, 122.0, w_ - 16.0, 144.0), sub, false);
        return;
    }
    let size = if hm.chars().count() > 5 { 44.0 } else { 52.0 };
    txt(dc, br, &hm, size, DWRITE_FONT_WEIGHT_SEMI_BOLD, center, rf(4.0, 34.0, w_ - 4.0, 100.0), ink, true);
    if !ampm.is_empty() {
        txt(dc, br, &ampm, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, center, rf(0.0, 96.0, w_, 112.0), sub, false);
    }
    txt(dc, br, &dia, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, center, rf(8.0, 114.0, w_ - 8.0, 132.0), sub, false);
    txt(dc, br, &data, 13.0, DWRITE_FONT_WEIGHT_MEDIUM, center, rf(8.0, 132.0, w_ - 8.0, 150.0), sub, false);
}
// ---------------------------------------------------------------- texto com quebra (Notas e Lembretes)
/// texto à esquerda, de cima para baixo, cortado com "…" no fim do retângulo (`wrap`: em várias linhas)
#[allow(clippy::too_many_arguments)]
unsafe fn txt_corte(dc: &Dc, br: &Br, s_: &str, size: f32, wgt: DWRITE_FONT_WEIGHT, r: RectF, cl: Cor, wrap: bool) {
    let Some(tf) = cjk::format(ui::dw(), &ui::family(), wgt, DWRITE_FONT_STYLE_NORMAL, size, "pt-br") else { return };
    let _ = comum::cjk::alinhar(&tf, DWRITE_TEXT_ALIGNMENT_LEADING);
    let _ = tf.SetParagraphAlignment(if wrap { DWRITE_PARAGRAPH_ALIGNMENT_NEAR } else { DWRITE_PARAGRAPH_ALIGNMENT_CENTER });
    let _ = comum::cjk::quebrar(&tf, if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
    let dots = ui::dw().CreateEllipsisTrimmingSign(&tf).ok();
    let t = DWRITE_TRIMMING { granularity: if wrap { DWRITE_TRIMMING_GRANULARITY_WORD } else { DWRITE_TRIMMING_GRANULARITY_CHARACTER }, delimiter: 0, delimiterCount: 0 };
    let _ = tf.SetTrimming(&t, dots.as_ref());
    br.SetColor(&cl);
    dc.DrawText(&w(s_), &tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
/// hora de gravação (100 ns) de um arquivo ou pasta; 0 se não existe
fn mtime_de(p: &std::path::Path) -> u64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64 / 100).unwrap_or(0)
}
/// "14:05" se for hoje, "Amanhã 9:00", senão a data curta ("sáb 6 de dez")
fn quando_curto(min: i64) -> String {
    let st = app2d::from_min(min);
    let hoje = app2d::day_start(app2d::now_min());
    let dia = app2d::day_start(min);
    let hora = shell::hora(&st, false, true);
    if dia == hoje {
        hora
    } else if dia > hoje && dia - hoje <= 1500 {
        format!("{} {hora}", tr("Amanhã"))
    } else {
        idioma::date(&st, idioma::D_WEEKDAY_SHORT)
    }
}
// ---------------------------------------------------------------- fase da Lua
/// (fração iluminada 0..1, idade 0..1: 0 = nova, 0,5 = cheia), pelo método curto do Meeus (cap. 48), sem rede
fn lua(unix: f64) -> (f64, f64) {
    let t = (unix / 86400.0 + 2440587.5 - 2451545.0) / 36525.0;
    let r = |g: f64| g.to_radians();
    let d = 297.8501921 + 445267.1114034 * t; // elongação média
    let m = 357.5291092 + 35999.0502909 * t; // anomalia do Sol
    let mp = 134.9633964 + 477198.8675055 * t; // anomalia da Lua
    let i = 180.0 - d - 6.289 * r(mp).sin() + 2.100 * r(m).sin() - 1.274 * r(2.0 * d - mp).sin() - 0.658 * r(2.0 * d).sin() - 0.214 * r(2.0 * mp).sin() - 0.110 * r(d).sin();
    ((1.0 + r(i).cos()) / 2.0, (180.0 - i).rem_euclid(360.0) / 360.0)
}
/// a próxima vez (unix) em que a idade passa por `alvo` (0 nova, 0,5 cheia), de hora em hora
fn lua_proxima(agora: f64, alvo: f64) -> f64 {
    let f = |u: f64| (lua(u).1 - alvo).rem_euclid(1.0);
    let mut ant = f(agora);
    for h in 1..=24 * 32 {
        let u = agora + h as f64 * 3600.0;
        let cur = f(u);
        if cur < ant {
            return u;
        }
        ant = cur;
    }
    agora
}
fn fase_nome(idade: f64) -> &'static str {
    let e = 0.02; // ~0,6 dia para cada lado das fases exatas
    if idade < e || idade > 1.0 - e {
        "Lua Nova"
    } else if (idade - 0.25).abs() < e {
        "Quarto Crescente"
    } else if (idade - 0.5).abs() < e {
        "Lua Cheia"
    } else if (idade - 0.75).abs() < e {
        "Quarto Minguante"
    } else if idade < 0.25 {
        "Lua Crescente"
    } else if idade < 0.5 {
        "Crescente Gibosa"
    } else if idade < 0.75 {
        "Minguante Gibosa"
    } else {
        "Lua Minguante"
    }
}
/// meio disco: o lado direito (sentido horário de cima para baixo) ou o esquerdo
fn meio_disco(cx: f32, cy: f32, r: f32, direita: bool) -> Option<ID2D1Geometry> {
    unsafe {
        let p = ui::d2d().CreatePathGeometry().ok()?;
        let sk = p.Open().ok()?;
        sk.BeginFigure(pt(cx, cy - r), D2D1_FIGURE_BEGIN_FILLED);
        let sweep = if direita { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE };
        sk.AddArc(&D2D1_ARC_SEGMENT { point: pt(cx, cy + r), size: D2D_SIZE_F { width: r, height: r }, rotationAngle: 0.0, sweepDirection: sweep, arcSize: D2D1_ARC_SIZE_SMALL });
        sk.EndFigure(D2D1_FIGURE_END_CLOSED);
        sk.Close().ok()?;
        p.cast().ok()
    }
}
/// a Lua: o disco apagado, a parte iluminada (meio disco ± a elipse do terminador) e os mares por cima.
/// No hemisfério sul (latitude do "Meu Local" do Tempo negativa) o lado iluminado é o outro.
unsafe fn desenha_lua(dc: &Dc, br: &Br, cx: f32, cy: f32, r: f32, k: f64, idade: f64, sul: bool) {
    br.SetColor(&c(0.20, 0.20, 0.22, 1.0));
    dc.FillEllipse(&ell(pt(cx, cy), r, r), br);
    let direita = (idade < 0.5) != sul;
    let rx = (r * (2.0 * k as f32 - 1.0).abs()).max(0.01);
    let term: Option<ID2D1Geometry> = ui::d2d().CreateEllipseGeometry(&ell(pt(cx, cy), rx, r)).ok().and_then(|e| e.cast().ok());
    let luz = combine(meio_disco(cx, cy, r, direita), term, if k >= 0.5 { D2D1_COMBINE_MODE_UNION } else { D2D1_COMBINE_MODE_EXCLUDE });
    if let Some(g) = luz {
        br.SetColor(&c(0.94, 0.93, 0.89, 1.0));
        dc.FillGeometry(&g, br, None);
    }
    br.SetColor(&c(0.30, 0.30, 0.34, 0.20));
    for (x, y, m) in [(-0.30f32, -0.25f32, 0.22f32), (0.05, -0.40, 0.15), (0.30, -0.05, 0.20), (-0.10, 0.18, 0.17), (0.22, 0.42, 0.11), (-0.44, 0.22, 0.10)] {
        dc.FillEllipse(&ell(pt(cx + x * r, cy + y * r), m * r, m * r), br);
    }
}
/// pequeno: o nome da fase, a iluminação e a Lua; médio: a Lua à esquerda, e à direita a próxima cheia e a próxima nova.
/// Fundo escuro como o do Mac (é a noite), também no modo claro.
unsafe fn paint_moon(dc: &Dc, br: &Br, w_: f32, h: f32, dark: bool) {
    if !dark {
        br.SetColor(&c(0.07, 0.07, 0.10, 1.0));
        dc.FillRoundedRectangle(&rr(rf(0.0, 0.0, w_, h), widget_radius(), widget_radius()), br);
    }
    let agora = unix_now();
    let (k, idade) = lua(agora);
    let nome = tr(fase_nome(idade));
    let ilum = tr("Iluminação: %ld%").replacen("%ld", &((k * 100.0).round() as i64).to_string(), 1);
    let (_, dlat, _) = cidade_padrao();
    let sul = shell::setting("tempoLat", &dlat).trim().parse::<f64>().unwrap_or(0.0) < 0.0;
    let sub = c(1.0, 1.0, 1.0, 0.6);
    if w_ < SMALL + 1.0 {
        txt_corte(dc, br, &nome, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, rf(16.0, 12.0, w_ - 12.0, 31.0), WHITE, false);
        txt_corte(dc, br, &ilum, 11.5, DWRITE_FONT_WEIGHT_MEDIUM, rf(16.0, 30.0, w_ - 12.0, 46.0), sub, false);
        desenha_lua(dc, br, w_ / 2.0, 106.0, 46.0, k, idade, sul);
        return;
    }
    let r = (h / 2.0 - 22.0).min(64.0);
    desenha_lua(dc, br, 20.0 + r, h / 2.0, r, k, idade, sul);
    let x = 20.0 + 2.0 * r + 22.0;
    txt_corte(dc, br, &nome, 17.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, rf(x, 18.0, w_ - 14.0, 42.0), WHITE, false);
    txt_corte(dc, br, &ilum, 12.5, DWRITE_FONT_WEIGHT_MEDIUM, rf(x, 42.0, w_ - 14.0, 60.0), sub, false);
    let data = |u: f64| idioma::cap(&idioma::date(&app2d::from_min((u / 60.0) as i64), idioma::D_WEEKDAY_SHORT));
    for (j, (rot, alvo)) in [("Próxima Lua Cheia", 0.5), ("Próxima Lua Nova", 0.0)].iter().enumerate() {
        let y = 78.0 + j as f32 * 38.0;
        txt_corte(dc, br, &tr(rot), 11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, rf(x, y, w_ - 14.0, y + 16.0), sub, false);
        txt_corte(dc, br, &data(lua_proxima(agora, *alvo)), 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, rf(x, y + 15.0, w_ - 14.0, y + 34.0), WHITE, false);
    }
}
// ---------------------------------------------------------------- Notas
struct NotaW {
    titulo: String,
    corpo: String,
    /// minutos desde 1970 (como os do Lembretes)
    quando: i64,
}
/// "\\n" e "\\r" do .nota (dados.rs do app Notas)
fn nota_unesc(s_: &str) -> String {
    let mut o = String::with_capacity(s_.len());
    let mut it = s_.chars();
    while let Some(ch) = it.next() {
        if ch == '\\' {
            match it.next() {
                Some('n') => o.push('\n'),
                Some('r') => {}
                Some(x) => o.push(x),
                None => o.push('\\'),
            }
        } else {
            o.push(ch);
        }
    }
    o
}
/// a nota mais recente (fora de Apagadas Recentemente e não vazia): %APPDATA%\Shell\Notas\*.nota, só leitura.
/// Formato: "chave=valor" até "---", depois um parágrafo por linha "estilo,lista,recuo,marcado,recolhido[,tipo]|atributos|texto"
fn nota_recente() -> Option<NotaW> {
    if crate::foto::exemplo() {
        let agora = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) / 60) as i64;
        return Some(NotaW { titulo: tr("Ideias para o fim de semana"), corpo: format!("• {}
• {}
• {}", tr("Trilha no parque"), tr("Testar o tema Tahoe"), tr("Café com os amigos")), quando: agora - 12 });
    }
    let dir = data_path("Notas");
    let mut fs: Vec<(u64, std::path::PathBuf)> = std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nota"))).map(|p| (mtime_de(&p), p)).collect();
    fs.sort_by(|a, b| b.0.cmp(&a.0));
    let mut melhor: Option<NotaW> = None;
    for (_, p) in fs.iter().take(12) {
        let Ok(b) = std::fs::read(p) else { continue };
        let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b);
        let t = String::from_utf8_lossy(b);
        let Some(sep) = t.find("\n---\n") else { continue };
        let (mut pasta, mut modif) = (String::new(), 0u64);
        for l in t[..sep].lines() {
            match l.trim_end_matches('\r').split_once('=') {
                Some(("pasta", v)) => pasta = v.to_string(),
                Some(("modificada", v)) => modif = v.parse().unwrap_or(0),
                _ => {}
            }
        }
        if pasta == "apagadas" {
            continue;
        }
        let mut linhas: Vec<String> = Vec::new();
        for l in t[sep + 5..].split('\n') {
            let l = l.strip_suffix('\r').unwrap_or(l);
            let Some(b1) = l.find('|') else { continue };
            let Some(b2) = l[b1 + 1..].find('|').map(|x| x + b1 + 1) else { continue };
            let n: Vec<i32> = l[..b1].split(',').map(|x| x.trim().parse().unwrap_or(0)).collect();
            if n.get(5).copied().unwrap_or(0) == 2 {
                continue; // anexo
            }
            let tx = nota_unesc(&l[b2 + 1..]).replace('\t', " ");
            if tx.trim().is_empty() {
                continue;
            }
            let marca = match n.get(1).copied().unwrap_or(0) {
                1 => "• ",
                2 => "– ",
                4 if n.get(3).copied().unwrap_or(0) != 0 => "✓ ",
                4 => "○ ",
                _ => "",
            };
            linhas.push(format!("{marca}{}", tx.trim()));
        }
        if linhas.is_empty() {
            continue;
        }
        // "modificada" é FILETIME (100 ns desde 1601)
        let quando = (modif.saturating_sub(116444736000000000) / 600_000_000) as i64;
        if melhor.as_ref().is_some_and(|m| m.quando >= quando) {
            continue;
        }
        let titulo = linhas.remove(0);
        melhor = Some(NotaW { titulo, corpo: linhas.join("\n"), quando });
    }
    melhor
}
/// o ícone do app Notas (bloco amarelo com linhas)
unsafe fn icone_notas(dc: &Dc, br: &Br, x: f32, y: f32, s_: f32) {
    br.SetColor(&c(1.0, 0.80, 0.0, 1.0));
    dc.FillRoundedRectangle(&rr(rf(x, y, x + s_, y + s_), s_ * 0.24, s_ * 0.24), br);
    br.SetColor(&WHITE);
    dc.FillRectangle(&rf(x, y + s_ * 0.30, x + s_, y + s_ * 0.36), br);
    br.SetColor(&c(1.0, 1.0, 1.0, 0.85));
    for i in 0..3 {
        let yy = y + s_ * (0.50 + i as f32 * 0.14);
        dc.FillRectangle(&rf(x + s_ * 0.18, yy, x + s_ * 0.82, yy + s_ * 0.05), br);
    }
}
/// a nota mais recente: o título, quando foi editada e o começo do texto (como o widget Nota do Mac)
unsafe fn paint_notes(dc: &Dc, br: &Br, w_: f32, h: f32, dark: bool) {
    if !dark {
        br.SetColor(&WHITE);
        dc.FillRoundedRectangle(&rr(rf(0.0, 0.0, w_, h), widget_radius(), widget_radius()), br);
    }
    let (ink, sub) = if dark { (WHITE, c(1.0, 1.0, 1.0, 0.6)) } else { (c(0.0, 0.0, 0.0, 0.88), c(0.0, 0.0, 0.0, 0.5)) };
    let amarelo = if dark { c(1.0, 0.80, 0.0, 1.0) } else { c(0.86, 0.62, 0.0, 1.0) };
    icone_notas(dc, br, 16.0, 15.0, 18.0);
    txt_corte(dc, br, &tr("Notas"), 13.0, DWRITE_FONT_WEIGHT_BOLD, rf(40.0, 14.0, w_ - 14.0, 34.0), amarelo, false);
    let Some(n) = nota_recente() else {
        txt(dc, br, &tr("Nenhuma nota"), 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, rf(0.0, h / 2.0 - 4.0, w_, h / 2.0 + 18.0), sub, false);
        return;
    };
    let grande = h > SMALL + 1.0;
    let ts = if grande { 17.0 } else { 14.0 };
    txt_corte(dc, br, &n.titulo, ts, DWRITE_FONT_WEIGHT_BOLD, rf(16.0, 42.0, w_ - 14.0, 42.0 + ts * 1.4), ink, false);
    let y = 42.0 + ts * 1.4;
    txt_corte(dc, br, &quando_curto(n.quando), 11.0, DWRITE_FONT_WEIGHT_MEDIUM, rf(16.0, y, w_ - 14.0, y + 16.0), sub, false);
    if !n.corpo.is_empty() {
        txt_corte(dc, br, &n.corpo, if grande { 14.0 } else { 12.0 }, DWRITE_FONT_WEIGHT_NORMAL, rf(16.0, y + 20.0, w_ - 14.0, h - 12.0), ink, true);
    }
}
// ---------------------------------------------------------------- Lembretes
struct LembreteW {
    titulo: String,
    /// minutos desde 1970; 0 = sem data
    due: i64,
    cor: i32,
}
/// os lembretes não concluídos (sem as subtarefas), com data primeiro e pela data: %APPDATA%\Shell\lembretes.txt,
/// só leitura. "L id nome cor" e "R id lista feito data título notas sinal repetição pai" (app Lembretes)
fn lembretes_abertos() -> Vec<LembreteW> {
    if crate::foto::exemplo() {
        let agora = app2d::now_min();
        return [(tr("Comprar flores"), agora + 90, 1), (tr("Ligar para a Ana"), agora + 60 * 26, 0), (tr("Atualizar o WacOS"), agora + 60 * 50, 4), (tr("Levar o carro à revisão"), 0, 2)].into_iter().map(|(titulo, due, cor)| LembreteW { titulo, due, cor }).collect();
    }
    let linhas: Vec<Vec<String>> = app2d::read_lines(&data_path("lembretes.txt")).iter().map(|l| app2d::split(l)).collect();
    let cores: Vec<(&str, i32)> = linhas.iter().filter(|f| f.len() >= 4 && f[0] == "L").map(|f| (f[1].as_str(), f[3].parse().unwrap_or(0))).collect();
    let mut v: Vec<LembreteW> = Vec::new();
    for f in &linhas {
        if f.len() < 8 || f[0] != "R" || f[3] == "1" {
            continue;
        }
        if f.len() >= 10 && f[9].parse::<i32>().unwrap_or(0) != 0 {
            continue; // subtarefa
        }
        let cor = cores.iter().find(|c_| c_.0 == f[2]).map(|c_| c_.1).unwrap_or(0);
        v.push(LembreteW { titulo: app2d::unesc(&f[5]), due: f[4].parse().unwrap_or(0), cor });
    }
    v.sort_by_key(|r| (r.due == 0, r.due));
    v
}
/// as cores das listas do app Lembretes
fn cor_lista(i: i32) -> Cor {
    const C: [(f32, f32, f32); 10] = [(10.0, 132.0, 255.0), (255.0, 69.0, 58.0), (255.0, 159.0, 10.0), (255.0, 214.0, 10.0), (48.0, 209.0, 88.0), (100.0, 210.0, 255.0), (191.0, 90.0, 242.0), (255.0, 55.0, 95.0), (172.0, 142.0, 104.0), (142.0, 142.0, 147.0)];
    let (r, g, b) = C[i.rem_euclid(10) as usize];
    c(r / 255.0, g / 255.0, b / 255.0, 1.0)
}
/// como o widget Lembretes do Mac: o ícone e o total em azul no alto, embaixo os próximos com o círculo vazio
unsafe fn paint_reminders(dc: &Dc, br: &Br, w_: f32, h: f32, dark: bool) {
    if !dark {
        br.SetColor(&WHITE);
        dc.FillRoundedRectangle(&rr(rf(0.0, 0.0, w_, h), widget_radius(), widget_radius()), br);
    }
    let (ink, sub) = if dark { (WHITE, c(1.0, 1.0, 1.0, 0.6)) } else { (c(0.0, 0.0, 0.0, 0.88), c(0.0, 0.0, 0.0, 0.5)) };
    let azul = cor_lista(0);
    let v = lembretes_abertos();
    // o ícone: círculo azul com a lista (três pontos e linhas)
    let (ix, iy, ir) = (28.0, 28.0, 13.0);
    br.SetColor(&azul);
    dc.FillEllipse(&ell(pt(ix, iy), ir, ir), br);
    br.SetColor(&WHITE);
    for j in 0..3 {
        let y = iy - 5.0 + j as f32 * 5.0;
        dc.FillEllipse(&ell(pt(ix - 5.0, y), 1.3, 1.3), br);
        dc.FillRectangle(&rf(ix - 2.5, y - 0.8, ix + 6.5, y + 0.8), br);
    }
    txt(dc, br, &v.len().to_string(), 28.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING, rf(w_ - 120.0, 10.0, w_ - 16.0, 46.0), azul, true);
    txt_corte(dc, br, &tr("Lembretes"), 13.0, DWRITE_FONT_WEIGHT_BOLD, rf(16.0, 46.0, w_ - 14.0, 64.0), azul, false);
    if v.is_empty() {
        txt(dc, br, &tr("Nenhum lembrete"), 12.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_LEADING, rf(16.0, 72.0, w_ - 14.0, 92.0), sub, false);
        return;
    }
    let largo = w_ > SMALL + 1.0;
    let passo = if largo { 25.0 } else { 23.0 };
    let (y0, cabe) = (70.0, ((h - 70.0 - 8.0) / passo).floor() as usize);
    let agora = app2d::now_min();
    for (j, r) in v.iter().take(cabe).enumerate() {
        let y = y0 + j as f32 * passo;
        br.SetColor(&cor_lista(r.cor));
        dc.DrawEllipse(&ell(pt(23.0, y + passo / 2.0), 6.5, 6.5), br, 1.4, None);
        let mut dir = w_ - 14.0;
        if largo && r.due != 0 {
            let q = quando_curto(r.due);
            let cl = if r.due < agora { RED } else { sub };
            txt(dc, br, &q, 11.5, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_TRAILING, rf(w_ - 150.0, y, w_ - 16.0, y + passo), cl, false);
            dir = w_ - 22.0 - width(&q, 11.5, DWRITE_FONT_WEIGHT_MEDIUM);
        }
        txt_corte(dc, br, &r.titulo, 12.5, DWRITE_FONT_WEIGHT_MEDIUM, rf(36.0, y, dir, y + passo), ink, false);
    }
}
// ---------------------------------------------------------------- hora e Relógio (PR #21 do GitHub)
/// a hora com o formato escolhido por quem chama (h12), sem olhar o da barra de menus: o mesmo texto do shell::hora
pub(crate) fn hora_em(st: &SYSTEMTIME, segundos: bool, ampm: bool, h12: bool) -> String {
    if h12 == shell::hora12() {
        return shell::hora(st, segundos, ampm);
    }
    if !h12 {
        return if segundos { format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond) } else { format!("{:02}:{:02}", st.wHour, st.wMinute) };
    }
    let h = match st.wHour % 12 {
        0 => 12,
        x => x,
    };
    let mut r = if segundos { format!("{h}:{:02}:{:02}", st.wMinute, st.wSecond) } else { format!("{h}:{:02}", st.wMinute) };
    if ampm {
        let mut suf = [0u16; 16];
        let n = unsafe { comum::windows::Win32::Globalization::GetLocaleInfoEx(PCWSTR::null(), if st.wHour < 12 { comum::windows::Win32::Globalization::LOCALE_S1159 } else { comum::windows::Win32::Globalization::LOCALE_S2359 }, Some(&mut suf)) };
        let sufixo = if n > 1 { from_w(&suf) } else if st.wHour < 12 { "AM".into() } else { "PM".into() };
        r += &format!(" {sufixo}");
    }
    r
}
/// o Relógio do WacOS na aba pedida ("" = Relógio Mundial, alarme, cronometro, temporizador; issue #99). O "ms-clock:" só
/// vale numa instalação antiga, sem ele: num PC sem o Relógio do Windows aparecia uma mensagem de erro
pub(crate) fn abrir_relogio(aba: &str) {
    let exe = format!("{}\\{}", shell::dir(), comum::nomes::EXE_CLOCK);
    if std::path::Path::new(&exe).exists() {
        shell::abrir(Some("open"), &exe, aba, &shell::dir(), SW_SHOWNORMAL);
    } else {
        shell::abrir(Some("open"), "ms-clock:", "", "", SW_SHOWNORMAL);
    }
}
// ---------------------------------------------------------------- tocando agora
/// os centros dos botões anterior, tocar/pausar e próxima, e a metade da largura de cada alvo
fn botoes_musica(w_: f32, h: f32) -> ([D2D_POINT_2F; 3], f32) {
    let (cx, cy, passo) = if h > SMALL + 1.0 {
        (w_ / 2.0, 314.0, 74.0)
    } else if w_ > SMALL + 1.0 {
        (255.0, 116.0, 54.0)
    } else {
        (w_ / 2.0, 138.0, 46.0)
    };
    ([pt(cx - passo, cy), pt(cx, cy), pt(cx + passo, cy)], passo / 2.0)
}
/// o botão no ponto (DIPs do widget): 0 anterior, 1 tocar/pausar, 2 próxima
fn botao_musica_em(w_: f32, h: f32, x: f32, y: f32) -> Option<usize> {
    let (b, meia) = botoes_musica(w_, h);
    b.iter().position(|p| (x - p.x).abs() <= meia && (y - p.y).abs() <= 24.0)
}
/// como o Tocando Agora da Central: pequeno com a capa em cima, médio com a capa à esquerda, grande com a capa grande
unsafe fn paint_music(dc: &Dc, br: &Br, w_: f32, h: f32, dark: bool) {
    let m = &s().musica;
    let (ink, sub) = if dark { (WHITE, c(1.0, 1.0, 1.0, 0.6)) } else { (c(0.0, 0.0, 0.0, 0.88), c(0.0, 0.0, 0.0, 0.5)) };
    let (grande, medio) = (h > SMALL + 1.0, w_ > SMALL + 1.0);
    // a capa, o texto (esquerda, direita, topo), o tamanho do título e o dos símbolos
    let (art, rad, tx, tsz, k) = if grande {
        (rf(w_ / 2.0 - 102.0, 22.0, w_ / 2.0 + 102.0, 226.0), 14.0, (20.0, w_ - 20.0, 238.0), 18.0, 1.6)
    } else if medio {
        (rf(16.0, 16.0, 154.0, 154.0), 12.0, (170.0, w_ - 16.0, 36.0), 15.0, 1.25)
    } else {
        (rf(16.0, 14.0, 68.0, 66.0), 9.0, (16.0, w_ - 12.0, 74.0), 13.0, 1.0)
    };
    let capa = if m.has && !m.art.is_empty() { ui::bitmap(&dc.cast().unwrap(), m.aw, m.ah, &m.art) } else { None };
    let lado = art.right - art.left;
    match capa.and_then(|b| Some((dc.CreateBitmapBrush(&b, None, None).ok()?, b.GetSize()))) {
        Some((bb, sz)) => {
            // preenche o quadrado, com o excesso cortado dos dois lados
            let z = (lado / sz.width).max(lado / sz.height);
            bb.SetInterpolationMode(D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
            bb.SetTransform(&Matrix3x2 { M11: z, M12: 0.0, M21: 0.0, M22: z, M31: art.left + (lado - sz.width * z) / 2.0, M32: art.top + (lado - sz.height * z) / 2.0 });
            dc.FillRoundedRectangle(&rr(art, rad, rad), &bb);
        }
        None => {
            br.SetColor(&c(ink.r, ink.g, ink.b, 0.12));
            dc.FillRoundedRectangle(&rr(art, rad, rad), br);
            let (cx, cy, q) = ((art.left + art.right) / 2.0, (art.top + art.bottom) / 2.0, lado * 0.2);
            central::sym(dc, br, "music.note", 0xE8D6, rf(cx - q, cy - q, cx + q, cy + q), sub);
        }
    }
    let al = if grande { DWRITE_TEXT_ALIGNMENT_CENTER } else { DWRITE_TEXT_ALIGNMENT_LEADING };
    let (x0, x1, y) = tx;
    let titulo = if m.has && !m.title.is_empty() { m.title.clone() } else { tr("Nada Tocando") };
    txt(dc, br, &corta(&titulo, tsz, DWRITE_FONT_WEIGHT_SEMI_BOLD, x1 - x0), tsz, DWRITE_FONT_WEIGHT_SEMI_BOLD, al, rf(x0, y, x1, y + tsz + 7.0), ink, false);
    if m.has {
        let asz = tsz - 1.5;
        txt(dc, br, &corta(&m.artist, asz, DWRITE_FONT_WEIGHT_MEDIUM, x1 - x0), asz, DWRITE_FONT_WEIGHT_MEDIUM, al, rf(x0, y + tsz + 5.0, x1, y + tsz * 2.0 + 10.0), sub, false);
    }
    let cor = if m.has { ink } else { sub };
    // não há "backward.fill" no pacote: o "forward.fill" espelhado, como na Ilha
    let simb = [("forward.fill", 0xE893, 10.0), if m.playing { ("pause.fill", 0xE769, 10.0) } else { ("play.fill", 0xE768, 10.0) }, ("forward.fill", 0xE893, 10.0)];
    for (i, (p, (nome, fb, q))) in botoes_musica(w_, h).0.iter().zip(simb).enumerate() {
        let q = q * k;
        let mut old = Matrix3x2::default();
        dc.GetTransform(&mut old);
        if i == 0 {
            dc.SetTransform(&mat::mul(&mat::scale(-1.0, 1.0, p.x, p.y), &old));
        }
        central::sym(dc, br, nome, fb, rf(p.x - q, p.y - q, p.x + q, p.y + q), cor);
        dc.SetTransform(&old);
    }
}
/// a thread de mídia da Ilha avisa: algo mudou no que está tocando
static MUSICA_WND: AtomicIsize = AtomicIsize::new(0);
pub fn musica_mudou() {
    let h = MUSICA_WND.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_WG_MUSIC, WPARAM(0), LPARAM(0));
        }
    }
}
/// o app que está tocando vem para a frente; sem nenhum, o Spotify ou, sem ele, o Música do WacOS
fn abre_musica() {
    let m = &s().musica;
    if m.has && (ilha::activate(&m.aumid) || !m.aumid.to_lowercase().contains("spotify")) {
        return;
    }
    let mut cb = 0u32;
    // a chave do comando, não só a do protocolo: a de um app removido pode sobrar (o ms-clock: ficou e dava erro)
    let tem = unsafe { RegGetValueW(HKEY_CLASSES_ROOT, w!("spotify\\shell\\open\\command"), PCWSTR::null(), RRF_RT_REG_SZ, None, None, Some(&mut cb)) }.is_ok();
    if tem {
        shell::abrir(Some("open"), "spotify:", "", "", SW_SHOWNORMAL);
    } else {
        shell::abrir(Some("open"), &format!("{}\\{}", shell::dir(), comum::nomes::EXE_MUSIC), "", &shell::dir(), SW_SHOWNORMAL);
    }
}
// ---------------------------------------------------------------- calendário
unsafe fn paint_calendar(dc: &Dc, br: &Br, w_: f32, h: f32, dark: bool) {
    if !dark {
        br.SetColor(&WHITE);
        dc.FillRoundedRectangle(&rr(rf(0.0, 0.0, w_, h), widget_radius(), widget_radius()), br);
    }
    paint_calendar_content(dc, br, w_, h, dark);
}

pub(crate) unsafe fn paint_calendar_content(dc: &Dc, br: &Br, w_: f32, h: f32, dark: bool) {
    const MONTHS: [&str; 12] = ["JANEIRO", "FEVEREIRO", "MARÇO", "ABRIL", "MAIO", "JUNHO", "JULHO", "AGOSTO", "SETEMBRO", "OUTUBRO", "NOVEMBRO", "DEZEMBRO"];
    let t = GetLocalTime();
    // médio: o dia da semana e o número grande à esquerda, o mês à direita; grande: o mês com tudo em dobro
    let k = if h > SMALL + 1.0 { 2.0 } else { 1.0 };
    let wide = k == 1.0 && w_ > SMALL + 56.0 && h < SMALL + 1.0;
    let ox = if wide { w_ - SMALL } else { (w_ - SMALL * k) / 2.0 };
    let ink = if dark { WHITE } else { c(0.0, 0.0, 0.0, 1.0) };
    if wide {
        txt(dc, br, &idioma::cap(&idioma::day_name(t.wDayOfWeek as i32, 0)), 13.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, rf(18.0, 16.0, ox, 34.0), RED, false);
        txt(dc, br, &t.wDay.to_string(), 72.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, rf(14.0, 30.0, ox, 120.0), ink, true);
        br.SetColor(&if dark { c(1.0, 1.0, 1.0, 0.15) } else { c(0.0, 0.0, 0.0, 0.10) });
        dc.DrawLine(pt(ox, 18.0), pt(ox, h - 18.0), br, 1.0, None);
    }
    txt(dc, br, &tr(MONTHS[t.wMonth as usize - 1]), 11.0 * k, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, rf(ox + 16.0 * k, 16.0 * k, w_, 33.0 * k), RED, false);
    let mut f = t;
    f.wDay = 1;
    f.wHour = 12;
    let mut ft = FILETIME::default();
    let _ = SystemTimeToFileTime(&f, &mut ft);
    let _ = FileTimeToSystemTime(&ft, &mut f);
    let start_dow = f.wDayOfWeek as i32;
    const DIM: [i32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let y = t.wYear as i32;
    let days = DIM[t.wMonth as usize - 1] + (t.wMonth == 2 && ((y % 4 == 0 && y % 100 != 0) || y % 400 == 0)) as i32;
    let rows = (start_dow + days + 6) / 7;
    let weekend = if dark { c(1.0, 1.0, 1.0, 0.45) } else { c(0.0, 0.0, 0.0, 0.40) };
    let heads: Vec<char> = if idioma::en() {
        "SMTWTFS".chars().collect()
    } else if idioma::pt() {
        "DSTQQSS".chars().collect()
    } else {
        // os outros idiomas: a inicial do nome mais curto do Windows
        (0..7).map(|d| idioma::cap(&idioma::day_name(d, 2)).chars().next().unwrap_or('?')).collect()
    };
    let (pitch_x, x0, top) = (21.2 * k, ox + 21.0 * k, 44.0 * k);
    let pitch_y = if rows > 5 { 17.0 } else { 19.8 } * k;
    for (cc, hd) in heads.iter().enumerate() {
        let x = x0 + cc as f32 * pitch_x;
        txt(dc, br, &hd.to_string(), 10.0 * k, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, rf(x - 10.0 * k, top - 8.0 * k, x + 10.0 * k, top + 8.0 * k), if dark { c(1.0, 1.0, 1.0, 0.55) } else { c(0.0, 0.0, 0.0, 0.45) }, false);
    }
    for d in 1..=days {
        let cell = start_dow + d - 1;
        let (cc, r) = (cell % 7, cell / 7);
        let (cx, cy) = (x0 + cc as f32 * pitch_x, top + 20.0 * k + r as f32 * pitch_y);
        let today = d == t.wDay as i32;
        if today {
            br.SetColor(&RED);
            dc.FillEllipse(&ell(pt(cx, cy), 9.0 * k, 9.0 * k), br);
        }
        txt(dc, br, &d.to_string(), 11.0 * k, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, rf(cx - 11.0 * k, cy - 8.0 * k, cx + 11.0 * k, cy + 8.0 * k), if today { WHITE } else if cc == 0 || cc == 6 { weekend } else { ink }, false);
    }
}
// ---------------------------------------------------------------- nascer e pôr do sol
unsafe fn paint_sun(dc: &Dc, br: &Br, st: Option<&ID2D1StrokeStyle>, w_: f32, h: f32, dark: bool) {
    let wx = wx();
    if !dark {
        let (top, bottom) = if wx.ok && !wx.day {
            (c(0.03, 0.06, 0.16, 1.0), c(0.12, 0.19, 0.35, 1.0))
        } else {
            (c(0.16, 0.40, 0.74, 1.0), c(0.36, 0.60, 0.88, 1.0))
        };
        if let Some(brush) = gradient(dc, 0.0, h, top, bottom) {
            let radius = widget_radius();
            dc.FillRoundedRectangle(&rr(rf(0.0, 0.0, w_, h), radius, radius), &brush);
        }
    }
    let now = unix_now();
    let (mut to_sunset, mut ev, mut other) = (false, 0.0, 0.0);
    if wx.ok {
        if now < wx.sunrise[0] {
            ev = wx.sunrise[0];
            other = wx.sunset[0];
        } else if now < wx.sunset[0] {
            to_sunset = true;
            ev = wx.sunset[0];
            other = wx.sunrise[1];
        } else {
            ev = wx.sunrise[1];
            other = wx.sunset[1];
        }
    }
    // cabeçalho
    let hx = 16.0;
    sun(dc, br, st, hx + 6.0, 22.0, 13.0, WHITE);
    txt(dc, br, &tr(if to_sunset { "PÔR DO SOL" } else { "NASCER DO SOL" }), 11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, rf(hx + 16.0, 14.0, w_, 30.0), c(1.0, 1.0, 1.0, 0.92), false);
    txt(dc, br, &if wx.ok { hour_min(ev, wx.utc_offset) } else { "--:--".into() }, 30.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, rf(hx - 1.0, 32.0, w_, 68.0), WHITE, true);
    // curva do dia: meia-noite embaixo, meio-dia em cima; a linha do horizonte passa no nascer do sol
    let (cy, a) = (104.0f32, 18.0f32);
    let y_of = |u: f32| cy + a * (2.0 * PI * u).cos();
    let horizon = if wx.ok { y_of(local_minute_of_day(wx.sunrise[0], wx.utc_offset) as f32 / 1440.0) } else { cy };
    br.SetColor(&c(1.0, 1.0, 1.0, 0.35));
    dc.DrawLine(pt(0.0, horizon), pt(w_, horizon), br, 1.0, None);
    for pass in 0..2 {
        // abaixo do horizonte apagada, acima clara
        let Ok(p) = ui::d2d().CreatePathGeometry() else { break };
        let Ok(sk) = p.Open() else { break };
        sk.BeginFigure(pt(0.0, y_of(0.0)), D2D1_FIGURE_BEGIN_HOLLOW);
        for i in 1..=96 {
            sk.AddLine(pt(w_ * i as f32 / 96.0, y_of(i as f32 / 96.0)));
        }
        sk.EndFigure(D2D1_FIGURE_END_OPEN);
        let _ = sk.Close();
        let clip = if pass == 0 { rf(0.0, horizon, w_, h) } else { rf(0.0, 0.0, w_, horizon) };
        dc.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
        br.SetColor(&c(1.0, 1.0, 1.0, if pass == 0 { 0.30 } else { 0.85 }));
        dc.DrawGeometry(&p, br, 2.0, st);
        dc.PopAxisAlignedClip();
    }
    if wx.ok {
        let u = local_minute_of_day(now, wx.utc_offset) as f32 / 1440.0;
        let (x, y) = (w_ * u, y_of(u));
        br.SetColor(&c(1.0, 1.0, 1.0, 0.25));
        dc.FillEllipse(&ell(pt(x, y), 8.0, 8.0), br);
        br.SetColor(&WHITE);
        dc.FillEllipse(&ell(pt(x, y), 5.0, 5.0), br);
        let bottom = format!("{}{}", tr(if to_sunset { "Nascer do sol: " } else { "Pôr do sol: " }), hour_min(other, wx.utc_offset));
        txt(dc, br, &bottom, 11.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_LEADING, rf(hx, 138.0, w_, 156.0), c(1.0, 1.0, 1.0, 0.85), false);
    }
}
// ---------------------------------------------------------------- janelas
fn scale_of(h: HWND) -> f32 {
    if s().foto_k > 0.0 {
        s().foto_k
    } else {
        ui::scale(h)
    }
}
/// o desenho do widget (dc já na escala, em DIPs a partir de 0,0); devolve a tinta do vidro de trás
unsafe fn draw_widget(dc: &Dc, kind: Kind, w_: f32, h: f32, glass: bool) -> (bool, Cor) {
    let st = s();
    let Ok(br) = dc.CreateSolidColorBrush(&WHITE, None) else { return (false, WHITE) };
    let caps = round_caps();
    let caps = caps.as_ref();
    let est = ui::icon_style(); // Tahoe/Golden Gate: Aparência > Estilo de ícones e widgets
    // só há vidro de verdade com o backdrop ligado e sem "Reduzir transparência" (com ela a tinta vira cor sólida e o
    // vidro claro saía branco, com o conteúdo branco por cima)
    st.vidro_widgets = (est == "transparente" || est == "tingido") && glass && !backdrop::current().reduce;
    let dark = st.dark || st.vidro_widgets; // vidro: o conteúdo em branco, como no modo escuro
    if st.vidro_widgets && !st.dark && est == "transparente" {
        // vidro claro sobre papel de parede claro: uma sombra fixa mantém o conteúdo legível
        br.SetColor(&c(0.0, 0.0, 0.0, 0.16));
        dc.FillRoundedRectangle(&rr(rf(0.0, 0.0, w_, h), widget_radius(), widget_radius()), &br);
    }
    let mut ceu = false;
    match kind {
        Kind::World => paint_world(dc, &br, caps, w_, h, dark),
        Kind::Weather => {
            let wx = wx();
            ceu = wx.ok || !dark;
            if ceu {
                let seconds = st.weather_animation.map_or(0.0, |(_, start)| start.elapsed().as_secs_f32());
                let opacity = if st.vidro_widgets { 0.62 } else { 1.0 };
                weather_background(dc, &mut st.weather_photos, rf(0.0, 0.0, w_, h), &wx, seconds, opacity);
            }
            paint_weather(dc, &br, w_, h, dark, &wx);
        }
        Kind::Clock => paint_clock(dc, &br, caps, w_, h, dark),
        Kind::Digital => paint_digital(dc, &br, w_, h, dark),
        Kind::Music => paint_music(dc, &br, w_, h, dark),
        Kind::Calendar => paint_calendar(dc, &br, w_, h, dark),
        Kind::Sun => paint_sun(dc, &br, caps, w_, h, dark),
        Kind::Moon => paint_moon(dc, &br, w_, h, dark),
        Kind::Notes => paint_notes(dc, &br, w_, h, dark),
        Kind::Reminders => paint_reminders(dc, &br, w_, h, dark),
    }
    if liquid::on() {
        liquid::rim(&dc.cast().unwrap(), rf(0.0, 0.0, w_, h), widget_radius(), dark, 0.9, 1.0, -1.0, -1.0); // Tahoe: contorno especular
    } else if dark {
        // borda clarinha do vidro
        br.SetColor(&c(1.0, 1.0, 1.0, 0.10));
        dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, w_ - 0.5, h - 0.5), widget_radius() - 0.5, widget_radius() - 0.5), &br, 1.0, None);
    }
    let mut tint = if dark {
        c(0.10, 0.10, 0.11, 0.38)
    } else if matches!(kind, Kind::Clock | Kind::Digital | Kind::Music) {
        c(0.96, 0.95, 1.0, 0.30)
    } else {
        c(1.0, 1.0, 1.0, 0.0)
    };
    if ceu && !st.vidro_widgets {
        // o céu do Tempo é opaco: sem a tinta escura atrás, que vazava nos cantos arredondados
        tint = c(0.0, 0.0, 0.0, 0.0);
    }
    if st.vidro_widgets {
        // vidro claro (Transparente) ou na cor de destaque (Tingido), o papel de parede aparece
        if est == "tingido" {
            let a = ui::accent();
            tint = c(a.r, a.g, a.b, 0.42);
        } else {
            tint = c(1.0, 1.0, 1.0, if st.dark { 0.12 } else { 0.22 });
        }
    }
    (dark, tint)
}
fn paint(i: usize) {
    paint_frame(i, true);
}
fn paint_frame(i: usize, update_backdrop: bool) {
    let st = s();
    let wd = &mut st.w[i];
    if !wd.on || wd.wnd.0.is_null() {
        return;
    }
    let sc = ui::scale(wd.wnd);
    let (wpx, hpx) = ((wd.w * sc).round() as i32, (wd.h * sc).round() as i32);
    let Some(dc) = ui::gpu_begin(&mut wd.s, wpx, hpx, sc) else { return };
    // o desenho cobre os pixels inteiros da janela: com 366,5 de largura a última coluna ficava pela metade e o vidro
    // escuro de trás aparecia como uma risca preta na borda (no céu do Tempo, que é opaco, dava para ver)
    let (kind, ww_, hh_, glass, back) = (wd.kind, wpx as f32 / sc, hpx as f32 / sc, wd.glass, wd.back);
    let (_, tint) = unsafe { draw_widget(&dc, kind, ww_, hh_, glass) };
    ui::gpu_end(&mut s().w[i].s);
    if glass && update_backdrop {
        backdrop::set(back, wpx as f32, hpx as f32, widget_radius() * sc, tint);
        if kind == Kind::Weather {
            // o céu opaco do Tempo não precisa do vidro: a borda serrilhada dele, somada à do céu, escurecia os quatro cantos
            backdrop::fade(back, if tint.a == 0.0 && !s().vidro_widgets { 0.0 } else { 1.0 }, 1.0, 0.0, 0.0);
        }
    }
}
const MAX_ENTER_CURVE_LEN: usize = 36;

fn workspace_enter_curves(stagger_idx: usize) -> ([f32; MAX_ENTER_CURVE_LEN], [f32; MAX_ENTER_CURVE_LEN], usize) {
    const SCALES: [f32; 21] = [
        0.850, 0.870, 0.894, 0.919, 0.944,
        0.967, 0.986, 1.001, 1.011, 1.017,
        1.018, 1.017, 1.014, 1.010, 1.007,
        1.004, 1.002, 1.001, 1.000, 1.000,
        1.000,
    ];
    const ALPHAS: [f32; 21] = [
        0.00, 0.05, 0.12, 0.21, 0.32,
        0.44, 0.56, 0.67, 0.77, 0.85,
        0.91, 0.96, 0.99, 1.00, 1.00,
        1.00, 1.00, 1.00, 1.00, 1.00,
        1.00,
    ];
    let delay = stagger_idx.min(5) * 3;
    let total = delay + SCALES.len();
    let mut sizes = [0.85f32; MAX_ENTER_CURVE_LEN];
    let mut alpha = [0.0f32; MAX_ENTER_CURVE_LEN];
    sizes[delay..total].copy_from_slice(&SCALES);
    alpha[delay..total].copy_from_slice(&ALPHAS);
    (sizes, alpha, total)
}

pub fn workspace_enter() {
    let reduce = !anim::workspace_anims() || s().windows_reduce_motion || weather_sky::windows_reduces_motion();
    let step_ms = 16.0 * anim::velocidade().max(0.5);
    for (i, widget) in s().w.iter().filter(|w| w.on && !w.wnd.0.is_null() && unsafe { IsWindowVisible(w.wnd) }.as_bool()).enumerate() {
        let scale = ui::scale(widget.wnd);
        let (cx, cy) = (widget.w * scale * 0.5, widget.h * scale * 0.5);
        if reduce {
            ui::gpu_motion(&widget.s, 1.0, cx, cy, 1.0);
            if widget.glass {
                backdrop::fade(widget.back, 1.0, 1.0, cx, cy);
            }
            continue;
        }
        let (sizes, alpha, len) = workspace_enter_curves(i);
        ui::gpu_motion_anim(&widget.s, cx, cy, &sizes[..len], &alpha[..len], step_ms);
        if widget.glass {
            backdrop::fade_anim(widget.back, cx, cy, &sizes[..len], &alpha[..len], step_ms);
        }
    }
}

fn paint_all() {
    for i in 0..s().w.len() {
        paint(i);
    }
}
fn class_of(h: HWND) -> String {
    let mut c_ = [0u16; 32];
    let n = unsafe { GetClassNameW(h, &mut c_) };
    String::from_utf16_lossy(&c_[..n.max(0) as usize])
}
/// a janela mais alta da área de trabalho (Progman / WorkerW): os widgets ficam logo acima dela
fn desktop_top() -> HWND {
    unsafe {
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.0.is_null() {
            if mesa::is_desk_class(&class_of(h)) && IsWindowVisible(h).as_bool() {
                return h;
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
    }
    HWND::default()
}
fn is_ours(h: HWND) -> bool {
    let st = s();
    !h.0.is_null() && (h == st.ghost || st.w.iter().any(|w| w.wnd == h || w.back == h))
}
fn place_at_desktop(i: usize) {
    let st = s();
    unsafe {
        let desk = desktop_top();
        let mut above = if desk.0.is_null() { HWND::default() } else { GetWindow(desk, GW_HWNDPREV).unwrap_or_default() };
        while !above.0.is_null() && is_ours(above) {
            above = GetWindow(above, GW_HWNDPREV).unwrap_or_default(); // acima dos outros widgets também
        }
        st.placing = true;
        // Discord (build-66): sem a janela da mesa visível (ainda não achada, ou escondida) os widgets iam para o TOPO e
        // cobriam os apps; aí ficam no fundo da pilha
        let depois = if desk.0.is_null() { HWND_BOTTOM } else if above.0.is_null() { HWND_TOP } else { above };
        let _ = SetWindowPos(st.w[i].wnd, depois, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        let _ = SetWindowPos(st.w[i].back, st.w[i].wnd, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        st.placing = false;
    }
}
/// alguém (o Explorer, "mostrar a mesa") pôs a mesa por cima dos widgets?
fn below_desktop(i: usize) -> bool {
    let me = s().w[i].wnd;
    unsafe {
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.0.is_null() {
            if h == me {
                return false;
            }
            if mesa::is_desk_class(&class_of(h)) && IsWindowVisible(h).as_bool() {
                return true;
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
    }
    false
}
// ---------------------------------------------------------------- grade
// Como no Mac: os widgets se encaixam em casas de 170 pt com 16 pt entre elas, contadas a partir do canto superior
// direito da tela (o médio ocupa duas casas). Arrastando, uma sombra mostra a casa livre mais perto e desliza até ela;
// ao soltar, o widget vai para a casa com a mola do sistema.
#[derive(Clone, Copy)]
struct Grid {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    sc: f32,
}
fn primary() -> HMONITOR {
    unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }
}
fn grid_now(h: HWND) -> Grid {
    let sc = scale_of(h);
    let r = if s().foto_k > 0.0 { s().foto_work } else { crate::principal::work_area_for(primary()) }; // a do Shell (issue #1)
    Grid { left: r.left as f32 / sc, top: r.top as f32 / sc, right: r.right as f32 / sc, bottom: r.bottom as f32 / sc, sc }
}
fn cols(w: &Widget) -> i32 {
    if w.w > SMALL + 1.0 {
        2
    } else {
        1
    }
}
/// o grande ocupa 2 × 2 casas
fn rows(w: &Widget) -> i32 {
    if w.h > SMALL + 1.0 {
        2
    } else {
        1
    }
}
/// issue #47: o passo na horizontal se estica um pouco (as colunas cobrem a largura toda, de margem a margem)
fn colunas(g: &Grid) -> i32 {
    1.max(((g.right - g.left - 2.0 * MARGIN - SMALL) / PITCH).floor() as i32 + 1)
}
fn passo_x(g: &Grid) -> f32 {
    let n = colunas(g);
    if n > 1 {
        (g.right - g.left - 2.0 * MARGIN - SMALL) / (n - 1) as f32
    } else {
        PITCH
    }
}
fn max_rc(g: &Grid, w: &Widget) -> i32 {
    0.max(colunas(g) - cols(w))
}
fn max_row(g: &Grid, w: &Widget) -> i32 {
    0.max(((g.bottom - g.top - 2.0 * MARGIN - w.h) / PITCH).floor() as i32)
}
/// rc: casa da borda direita do widget, contando da direita
fn cell_px(g: &Grid, w: &Widget, rc: i32, row: i32) -> POINT {
    let x = g.right - MARGIN - w.w - rc as f32 * passo_x(g);
    let y = g.top + MARGIN + row as f32 * PITCH;
    POINT { x: (x * g.sc).round() as i32, y: (y * g.sc).round() as i32 }
}
fn overlaps(i: usize, rc: i32, row: i32) -> bool {
    let st = s();
    let w = &st.w[i];
    let (a0, a1, r0, r1) = (rc, rc + cols(w) - 1, row, row + rows(w) - 1);
    st.w.iter().enumerate().any(|(j, o)| {
        if j == i || !o.on || o.rc < 0 {
            return false;
        }
        let (b0, b1, s0, s1) = (o.rc, o.rc + cols(o) - 1, o.row, o.row + rows(o) - 1);
        a0 <= b1 && b0 <= a1 && r0 <= s1 && s0 <= r1
    })
}
/// os dois widgets ocupam alguma casa em comum
fn colidem(a: usize, b: usize) -> bool {
    let st = s();
    let (x, y) = (&st.w[a], &st.w[b]);
    x.rc <= y.rc + cols(y) - 1 && y.rc <= x.rc + cols(x) - 1 && x.row <= y.row + rows(y) - 1 && y.row <= x.row + rows(x) - 1
}
/// arrastando por cima de outros widgets: como no Mac, o arrastado fica na casa embaixo do cursor e os que estavam nela
/// vão para a casa livre mais perto (voltam para a casa deles quando ele sai de cima). Sem lugar para eles, vale a casa
/// livre mais perto para o arrastado, como antes
/// a casa mais perto do widget arrastado, ocupada ou não
fn casa_embaixo(g: &Grid, d: usize, p: POINT) -> (i32, i32) {
    let st = s();
    let (mut best, mut trc, mut trow) = (f64::MAX, 0, 0);
    for r in 0..=max_row(g, &st.w[d]) {
        for cc in 0..=max_rc(g, &st.w[d]) {
            let q = cell_px(g, &st.w[d], cc, r);
            let dist = ((q.x - p.x) as f64).powi(2) + ((q.y - p.y) as f64).powi(2);
            if dist < best {
                (best, trc, trow) = (dist, cc, r);
            }
        }
    }
    (trc, trow)
}
/// o cursor parou na casa nova: os outros abrem espaço (chamado pelos quadros enquanto arrasta)
fn aplica_casa_pendente() {
    let st = s();
    let (Some(d), Some((_, desde, p))) = (st.drag, st.casa_pendente) else { return };
    if !st.dragging || anim::now() - desde < 120.0 {
        return;
    }
    st.casa_pendente = None;
    let g = grid_now(st.w[d].wnd);
    abre_espaco(&g, d, p);
    st.ghost_to = cell_px(&g, &st.w[d], st.target_rc, st.target_row);
}
fn abre_espaco(g: &Grid, d: usize, p: POINT) {
    let st = s();
    let (mut trc, mut trow) = casa_embaixo(g, d, p);
    if (trc, trow) == (st.target_rc, st.target_row) {
        return;
    }
    let volta = |st: &mut S| {
        for j in 0..st.w.len() {
            if j != d {
                if let Some(&(rc, row)) = st.casa_antes.get(j) {
                    (st.w[j].rc, st.w[j].row) = (rc, row);
                }
            }
        }
    };
    volta(st);
    (st.w[d].rc, st.w[d].row) = (trc, trow);
    let mut cabe = true;
    for j in 0..st.w.len() {
        if j == d || !st.w[j].on || st.w[j].rc < 0 || !colidem(d, j) {
            continue;
        }
        let casa = cell_px(g, &st.w[j], st.w[j].rc, st.w[j].row);
        st.w[j].rc = -1;
        let (rc, row) = nearest(g, j, casa);
        if overlaps(j, rc, row) {
            cabe = false;
            break;
        }
        (st.w[j].rc, st.w[j].row) = (rc, row);
    }
    st.w[d].rc = -1;
    if !cabe {
        volta(st);
        (trc, trow) = nearest(g, d, p);
    }
    (st.target_rc, st.target_row) = (trc, trow);
    for j in 0..st.w.len() {
        if j != d && st.w[j].on && st.w[j].rc >= 0 {
            let to = cell_px(g, &st.w[j], st.w[j].rc, st.w[j].row);
            animate_to(j, to);
        }
    }
}
/// a casa livre mais perto de px (canto superior esquerdo do widget, em px)
fn nearest(g: &Grid, i: usize, px: POINT) -> (i32, i32) {
    let w = &s().w[i];
    let (mut best, mut rc, mut row) = (f64::MAX, 0, 0);
    for r in 0..=max_row(g, w) {
        for cc in 0..=max_rc(g, w) {
            if overlaps(i, cc, r) {
                continue;
            }
            let p = cell_px(g, w, cc, r);
            let (dx, dy) = ((p.x - px.x) as f64, (p.y - px.y) as f64);
            let d = dx * dx + dy * dy;
            if d < best {
                best = d;
                rc = cc;
                row = r;
            }
        }
    }
    (rc, row)
}
fn default_cell(k: Kind) -> (i32, i32) {
    match k {
        Kind::Weather => (0, 0),
        Kind::World => (2, 0),
        Kind::Clock => (1, 1),
        Kind::Calendar => (0, 1),
        Kind::Sun => (2, 1),
        Kind::Digital => (3, 1),
        Kind::Moon => (4, 0),
        Kind::Notes => (5, 0),
        Kind::Reminders => (4, 1),
        Kind::Music => (0, 2),
    }
}
fn move_win(i: usize, x: i32, y: i32) {
    let st = s();
    st.placing = true;
    unsafe {
        if let Ok(d) = BeginDeferWindowPos(2) {
            let d = DeferWindowPos(d, st.w[i].back, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE).ok();
            let d = d.and_then(|d| DeferWindowPos(d, st.w[i].wnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE).ok());
            if let Some(d) = d {
                let _ = EndDeferWindowPos(d);
            }
        }
    }
    st.placing = false;
}
fn animate(on: bool) {
    ui::frame_clock(s().timer, WM_WG_FRAME, on);
    s().last_frame = anim::now();
}
fn animate_to(i: usize, to: POINT) {
    let st = s();
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(st.w[i].wnd, &mut r);
    }
    // já indo para lá: não recomeça a mola (arrastando por cima dos outros, cada casa nova recomeçava todas e os widgets
    // e a sombra davam trancos)
    if st.moves.iter().any(|m| m.w == i && m.to == to) {
        return;
    }
    st.moves.retain(|m| m.w != i);
    if r.left == to.x && r.top == to.y {
        return;
    }
    st.moves.push(Move { w: i, from: POINT { x: r.left, y: r.top }, to, t0: anim::now(), px: r.left as f64, py: r.top as f64 });
    if !st.dragging {
        animate(true); // arrastando, o relógio dos quadros já está ligado
    }
}
fn paint_ghost(i: usize) {
    let st = s();
    let (ww_, hh_) = (st.w[i].w, st.w[i].h);
    let sc = ui::scale(st.w[i].wnd);
    let (wpx, hpx) = ((ww_ * sc).round() as i32, (hh_ * sc).round() as i32);
    let Some(rt) = ui::begin(&mut st.ghost_s, wpx, hpx, sc) else { return };
    unsafe {
        rt.Clear(Some(&c(0.0, 0.0, 0.0, 0.0)));
        if let Ok(br) = rt.CreateSolidColorBrush(&c(1.0, 1.0, 1.0, if st.dark { 0.10 } else { 0.22 }), None) {
            let r = rr(rf(1.0, 1.0, ww_ - 1.0, hh_ - 1.0), widget_radius() - 1.0, widget_radius() - 1.0);
            rt.FillRoundedRectangle(&r, &br);
            br.SetColor(&c(1.0, 1.0, 1.0, if st.dark { 0.30 } else { 0.55 }));
            rt.DrawRoundedRectangle(&r, &br, 1.5, None);
        }
    }
    ui::end(&mut st.ghost_s, true, POINT { x: st.gx as i32, y: st.gy as i32 });
}
fn frame() {
    let st = s();
    let now = anim::now();
    // arrastando: os quadros chegavam a cada ~5 ms, um colado no outro, e a fila nunca esvaziava; o Windows só entrega
    // o movimento do mouse com a fila vazia, então o widget arrastado ficava parado até 200 ms (os trancos)
    if st.dragging && now - st.last_frame < 14.0 {
        return;
    }
    aplica_casa_pendente();
    let dur = anim::spring_duration(mola_resp(), mola_amort());
    let mut i = 0;
    // arrastando: os empurrados seguem o destino com suavização exponencial; trocar de destino no meio do caminho
    // mantém a velocidade (a mola recomeçava do zero e dava microtrancos)
    let dt = 50f64.min(now - st.last_frame).max(0.0);
    let k = 1.0 - (-dt / 70.0).exp();
    while st.dragging && i < st.moves.len() {
        let m = &mut st.moves[i];
        let (dx, dy) = (m.to.x as f64 - m.px, m.to.y as f64 - m.py);
        if dx.abs() < 0.75 && dy.abs() < 0.75 {
            let (w, to) = (m.w, m.to);
            move_win(w, to.x, to.y);
            st.moves.remove(i);
            continue;
        }
        m.px += dx * k;
        m.py += dy * k;
        let (w, x, y) = (m.w, m.px.round() as i32, m.py.round() as i32);
        // se soltar no meio do caminho, a mola parte daqui
        m.from = POINT { x, y };
        m.t0 = now;
        move_win(w, x, y);
        i += 1;
    }
    while i < st.moves.len() {
        let (w, from, to, t0) = (st.moves[i].w, st.moves[i].from, st.moves[i].to, st.moves[i].t0);
        let t = ((now - t0) / 1000.0) as f32;
        if t >= dur {
            move_win(w, to.x, to.y);
            st.moves.remove(i);
            continue;
        }
        let p = anim::spring(t, mola_resp(), mola_amort());
        move_win(w, (from.x as f32 + (to.x - from.x) as f32 * p).round() as i32, (from.y as f32 + (to.y - from.y) as f32 * p).round() as i32);
        i += 1;
    }
    unsafe {
        if !st.ghost.0.is_null() && IsWindowVisible(st.ghost).as_bool() {
            // a sombra segue a casa de destino, suave (sem degrau)
            let dt = 50f64.min(now - st.last_frame);
            let k = 1.0 - (-dt / 55.0).exp();
            st.gx += (st.ghost_to.x as f64 - st.gx) * k;
            st.gy += (st.ghost_to.y as f64 - st.gy) * k;
            let _ = SetWindowPos(st.ghost, None, st.gx.round() as i32, st.gy.round() as i32, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            if !st.dragging && (st.ghost_to.x as f64 - st.gx).abs() < 0.5 && (st.ghost_to.y as f64 - st.gy).abs() < 0.5 && st.moves.is_empty() {
                let _ = ShowWindow(st.ghost, SW_HIDE);
            }
        }
        st.last_frame = now;
        if st.moves.is_empty() && !st.dragging && !(!st.ghost.0.is_null() && IsWindowVisible(st.ghost).as_bool()) {
            animate(false);
        }
    }
}
fn save_cell(i: usize) {
    let w = &s().w[i];
    shell::set_setting(&format!("widget.{}", w.id), &format!("g:{},{}", w.rc, w.row));
}
fn parse2(s_: &str) -> Option<(i32, i32)> {
    let (a, b) = s_.split_once(',')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}
fn largura(g: &Grid, colunas: i32) -> f32 {
    if colunas == 2 {
        SMALL + passo_x(g)
    } else {
        SMALL
    }
}
fn position(i: usize, reset: bool, animate_: bool) {
    let st = s();
    let g = grid_now(st.w[i].wnd);
    // PR #291: um widget largo ocupa duas colunas reais, incluindo o espaço extra de passo_x; assim as bordas dele
    // continuam alinhadas às de dois widgets pequenos na mesma grade
    st.w[i].w = largura(&g, cols(&st.w[i]));
    let saved = if reset { String::new() } else { shell::setting(&format!("widget.{}", st.w[i].id), "") };
    st.w[i].rc = -1;
    let (mut rc, mut row) = if let Some(x) = saved.strip_prefix("g:").and_then(parse2) {
        x
    } else if let Some((a, b)) = parse2(&saved) {
        nearest(&g, i, POINT { x: a, y: b }) // posição antiga, em px
    } else {
        default_cell(st.w[i].kind)
    };
    rc = rc.clamp(0, max_rc(&g, &st.w[i]));
    row = row.clamp(0, max_row(&g, &st.w[i]));
    if overlaps(i, rc, row) {
        (rc, row) = nearest(&g, i, cell_px(&g, &st.w[i], rc, row));
    }
    st.w[i].rc = rc;
    st.w[i].row = row;
    if st.foto_k > 0.0 {
        return;
    }
    encaixa(i, &g, animate_);
}
/// põe as janelas na casa e no tamanho do widget
fn encaixa(i: usize, g: &Grid, animate_: bool) {
    let st = s();
    let p = cell_px(g, &st.w[i], st.w[i].rc, st.w[i].row);
    let (wpx, hpx) = ((st.w[i].w * g.sc).round() as i32, (st.w[i].h * g.sc).round() as i32);
    st.placing = true;
    let fl = SWP_NOZORDER | SWP_NOACTIVATE | if animate_ { SWP_NOMOVE } else { SET_WINDOW_POS_FLAGS(0) };
    unsafe {
        let _ = SetWindowPos(st.w[i].back, None, p.x, p.y, wpx, hpx, fl);
        let _ = SetWindowPos(st.w[i].wnd, None, p.x, p.y, wpx, hpx, fl);
    }
    st.placing = false;
    if animate_ {
        animate_to(i, p);
    }
}
fn show(i: usize, on: bool) {
    let st = s();
    st.w[i].on = on;
    if !on {
        st.w[i].rc = -1; // a casa fica livre
    }
    unsafe {
        if on {
            if st.w[i].kind == Kind::Music {
                MUSICA_WND.store(st.timer.0 as isize, Ordering::Relaxed);
                ilha::media_start(); // a mesma thread da Ilha, mesmo com ela desligada
                ilha::tocando(&mut st.musica);
            }
            position(i, false, false);
            let _ = ShowWindow(st.w[i].back, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(st.w[i].wnd, SW_SHOWNOACTIVATE);
            place_at_desktop(i);
            paint(i);
        } else {
            if st.w[i].kind == Kind::Music {
                MUSICA_WND.store(0, Ordering::Relaxed);
            }
            let _ = ShowWindow(st.w[i].wnd, SW_HIDE);
            let _ = ShowWindow(st.w[i].back, SW_HIDE);
        }
    }
}
/// tamanho (issue #39): widget.<id>.tam = p, m ou g. O Nascer do Sol e a Lua não têm o grande.
fn tem_tamanho(k: Kind, t: char) -> bool {
    !((k == Kind::Sun || k == Kind::Moon) && t == 'g')
}
fn tamanho_padrao(k: Kind) -> char {
    if matches!(k, Kind::Weather | Kind::World | Kind::Music) {
        'm'
    } else {
        'p'
    }
}
fn aplica_tamanho(i: usize, mut t: char) {
    let w = &mut s().w[i];
    if !tem_tamanho(w.kind, t) {
        t = tamanho_padrao(w.kind);
    }
    w.w = if t == 'p' { SMALL } else { MEDIUM };
    w.h = if t == 'g' { LARGE } else { SMALL };
}
fn tamanho_de(w: &Widget) -> char {
    if w.h > SMALL + 1.0 {
        'g'
    } else if w.w > SMALL + 1.0 {
        'm'
    } else {
        'p'
    }
}
/// colunas e linhas de um tamanho
fn casas(t: char) -> (i32, i32) {
    (if t == 'p' { 1 } else { 2 }, if t == 'g' { 2 } else { 1 })
}
/// o canto no ponto (DIPs do widget): (esquerda, topo)
fn canto_em(w_: f32, h: f32, x: f32, y: f32) -> Option<(bool, bool)> {
    const ALCA: f32 = 20.0;
    let lado = |v: f32, max: f32| if v < ALCA { Some(true) } else if v > max - ALCA { Some(false) } else { None };
    Some((lado(x, w_)?, lado(y, h)?))
}
/// o tamanho mais perto de w_ × h (DIPs); no empate fica o atual. `largo`: a largura do médio e do grande
fn tamanho_perto(k: Kind, atual: char, w_: f32, h: f32, largo: f32) -> char {
    let dist = |t: char| (w_ - if t == 'p' { SMALL } else { largo }).powi(2) + (h - if t == 'g' { LARGE } else { SMALL }).powi(2);
    ['p', 'm', 'g'].into_iter().filter(|&t| tem_tamanho(k, t)).fold(atual, |m, t| if dist(t) < dist(m) - 1.0 { t } else { m })
}
/// a casa de um tamanho novo com o canto oposto ao puxado parado (pode cair fora da grade)
fn casa_do_canto(c_: &Canto, t: char) -> (i32, i32) {
    let ((c0, r0), (c1, r1)) = (casas(c_.tam), casas(t));
    (if c_.esq { c_.rc } else { c_.rc + c0 - c1 }, if c_.topo { c_.row + r0 - r1 } else { c_.row })
}
/// o ponteiro do mouse está num canto do widget?
fn canto_do_mouse(i: usize) -> Option<(bool, bool)> {
    let wd = &s().w[i];
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
        let _ = ScreenToClient(wd.wnd, &mut p);
    }
    let k = scale_of(wd.wnd);
    canto_em(wd.w, wd.h, p.x as f32 / k, p.y as f32 / k)
}
/// puxado por um canto: passa pelos tamanhos do menu. Sem espaço ali, a casa livre mais perto; sem nenhuma, não muda
fn puxa_canto(i: usize, c_: &Canto, dx: i32, dy: i32) {
    let st = s();
    let g = grid_now(st.w[i].wnd);
    let (dx, dy) = (dx as f32 / g.sc, dy as f32 / g.sc);
    let (w_, h) = (c_.w + if c_.esq { -dx } else { dx }, c_.h + if c_.topo { -dy } else { dy });
    let antes = (tamanho_de(&st.w[i]), st.w[i].rc, st.w[i].row);
    let t = tamanho_perto(st.w[i].kind, antes.0, w_, h, largura(&g, 2));
    if t == antes.0 {
        return;
    }
    let poe = |t: char| {
        aplica_tamanho(i, t);
        s().w[i].w = largura(&g, casas(t).0);
    };
    poe(t);
    let (rc, row) = casa_do_canto(c_, t);
    let (mut rc, mut row) = (rc.clamp(0, max_rc(&g, &st.w[i])), row.clamp(0, max_row(&g, &st.w[i])));
    if overlaps(i, rc, row) {
        (rc, row) = nearest(&g, i, cell_px(&g, &st.w[i], rc, row));
    }
    if overlaps(i, rc, row) {
        poe(antes.0);
        return;
    }
    st.w[i].rc = rc;
    st.w[i].row = row;
    encaixa(i, &g, false);
    paint(i);
}
fn of(h: HWND) -> Option<usize> {
    s().w.iter().position(|w| w.wnd == h || w.back == h)
}
// O widget de Lembretes reutiliza a janela aberta, sem mudar os outros atalhos do app.
fn mostra_lembretes(app: &str) -> bool {
    unsafe {
        let Ok(h) = FindWindowW(w!("LembretesJanela"), None) else { return false };
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == 0 || !apps::exe_of_pid(pid).eq_ignore_ascii_case(app) || !IsWindow(h).as_bool() {
            return false;
        }
        if IsIconic(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_RESTORE);
        } else if !IsWindowVisible(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_SHOW);
        }
        let popup = GetLastActivePopup(h);
        let alvo = if !popup.0.is_null() && IsWindowVisible(popup).as_bool() && IsWindowEnabled(popup).as_bool() { popup } else { h };
        shell::traz_pra_frente(alvo);
        let _ = SetForegroundWindow(alvo);
        true
    }
}
fn click(i: usize) {
    let target: String = match s().w[i].kind {
        Kind::Weather | Kind::Sun | Kind::Moon => {
            // como no Mac: o widget abre o app Tempo (a Lua também: lá ficam as fases)
            let app = format!("{}\\{}", shell::dir(), comum::nomes::EXE_WEATHER);
            if std::path::Path::new(&app).exists() {
                shell::abrir(Some("open"), &app, "", &shell::dir(), SW_SHOWNORMAL);
                return;
            }
            format!("https://www.google.com/search?q=tempo+{}", city()).replace(' ', "+")
        }
        Kind::Clock | Kind::World | Kind::Digital => {
            abrir_relogio("");
            return;
        }
        Kind::Music => {
            // a mão soltou num dos botões, ou no resto do widget
            let wd = &s().w[i];
            let mut p = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut p);
                let _ = ScreenToClient(wd.wnd, &mut p);
            }
            let k = scale_of(wd.wnd);
            match botao_musica_em(wd.w, wd.h, p.x as f32 / k, p.y as f32 / k).filter(|_| s().musica.has) {
                Some(b) => ilha::media_cmd([3, 1, 2][b], 0.0),
                None => abre_musica(),
            }
            return;
        }
        Kind::Calendar => {
            // o app Calendário do WacOS (o "outlookcal:" dá erro sem o Outlook; PR #262)
            let app = format!("{}\\{}", shell::dir(), comum::nomes::EXE_CALENDAR);
            if std::path::Path::new(&app).exists() {
                shell::abrir(Some("open"), &app, "", &shell::dir(), SW_SHOWNORMAL);
                return;
            }
            "outlookcal:".into()
        }
        Kind::Notes | Kind::Reminders => {
            // os apps do WacOS; sem eles não há o que abrir
            let exe = if s().w[i].kind == Kind::Notes { comum::nomes::EXE_NOTES } else { comum::nomes::EXE_REMINDERS };
            let app = format!("{}\\{}", shell::dir(), exe);
            if s().w[i].kind == Kind::Reminders && mostra_lembretes(&app) {
                return;
            }
            if std::path::Path::new(&app).exists() {
                shell::abrir(Some("open"), &app, "", &shell::dir(), SW_SHOWNORMAL);
            }
            return;
        }
    };
    shell::abrir(Some("open"), &target, "", "", SW_SHOWNORMAL);
}
/// Relógio Digital > Formato da Hora (widget.digital.formato); vazio: o da barra de menus
const FORMATOS: [(&str, &str); 3] = [("Automático", ""), ("12 horas", "12"), ("24 horas", "24")];
/// wd nulo: "Editar Widgets…" da mesa (só ligar/desligar e organizar)
fn menu(wd: Option<usize>, p: POINT) {
    let st = s();
    let mut items: Vec<ctxmenu::Item> = st.w.iter().enumerate().map(|(i, w)| ctxmenu::Item { label: tr(w.name), id: 10 + i as i32, checked: w.on, ..Default::default() }).collect();
    items.push(ctxmenu::Item::sep());
    let mut cidades_menu: Vec<String> = Vec::new();
    // Tempo e Nascer do Sol: o local é o "Meu Local" do app Tempo; daqui abre o Tempo já na busca
    if let Some(i) = wd {
        if st.w[i].kind == Kind::Weather || st.w[i].kind == Kind::Sun {
            items.push(ctxmenu::Item::new(tr("Editar Local…"), 3));
        }
        if st.w[i].kind == Kind::World {
            items.push(ctxmenu::Item::new(tr("Editar Cidades…"), 4));
        }
        if matches!(st.w[i].kind, Kind::Clock | Kind::Digital) {
            items.push(menu_cidade(st.w[i].id, &mut cidades_menu));
        }
        if st.w[i].kind == Kind::Digital {
            let f = shell::setting("widget.digital.formato", "");
            let sub = FORMATOS.iter().enumerate().map(|(k, (nome, v))| ctxmenu::Item { label: tr(nome), id: 40 + k as i32, checked: f == *v, ..Default::default() }).collect();
            items.push(ctxmenu::Item { label: tr("Formato da Hora"), sub, ..Default::default() });
        }
        for (k, (nome, t)) in [("Pequeno", 'p'), ("Médio", 'm'), ("Grande", 'g')].iter().enumerate() {
            if !tem_tamanho(st.w[i].kind, *t) {
                continue;
            }
            items.push(ctxmenu::Item { label: tr(nome), id: 20 + k as i32, checked: tamanho_de(&st.w[i]) == *t, ..Default::default() });
        }
        items.push(ctxmenu::Item::sep());
        items.push(ctxmenu::Item::new(tr("Remover Widget"), 1));
    }
    items.push(ctxmenu::Item::new(tr("Organizar Widgets"), 2));
    let id = unsafe {
        let fg = GetForegroundWindow();
        let ft = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let me = GetCurrentThreadId();
        let att = ft != 0 && ft != me && AttachThreadInput(me, ft, true).as_bool();
        // visível só enquanto o menu está aberto: sempre visível, o Windows passava o foco para ela ao
        // minimizar a janela da frente, e o teclado ia para uma janela invisível (#199)
        let _ = ShowWindow(st.menu_owner, SW_SHOWNA);
        let _ = SetForegroundWindow(st.menu_owner);
        if att {
            let _ = AttachThreadInput(me, ft, false);
        }
        let id = ctxmenu::show_items(st.menu_owner, p, &items);
        let _ = ShowWindow(st.menu_owner, SW_HIDE);
        id
    };
    if id == 3 {
        let exe = format!("{}\\{}", shell::dir(), comum::nomes::EXE_WEATHER);
        shell::abrir(Some("open"), &exe, "--meu-local", &shell::dir(), SW_SHOWNORMAL);
    } else if id == 4 {
        abrir_relogio("");
    } else if let (Some(i), Some((_, v))) = (wd, FORMATOS.get((id - 40) as usize)) {
        shell::set_setting("widget.digital.formato", v);
        paint(i);
    } else if let (Some(i), Some(v)) = (wd, cidades_menu.get((id - ID_CIDADE) as usize)) {
        shell::set_setting(&format!("widget.{}.cidade", st.w[i].id), v);
        paint(i);
    } else if (20..=22).contains(&id) && wd.is_some() {
        // outro tamanho: a mesma casa, ou a livre mais perto se não couber
        let i = wd.unwrap();
        let t = ['p', 'm', 'g'][(id - 20) as usize];
        if t != tamanho_de(&st.w[i]) {
            aplica_tamanho(i, t);
            shell::set_setting(&format!("widget.{}.tam", st.w[i].id), &t.to_string());
            position(i, false, false);
            save_cell(i);
            place_at_desktop(i);
            paint(i);
        }
    } else if id == 1 && wd.is_some() {
        let i = wd.unwrap();
        show(i, false);
        shell::set_setting(&format!("widget.{}.on", st.w[i].id), "0");
    } else if id == 2 {
        for w in st.w.iter_mut() {
            w.rc = -1;
        }
        for i in 0..st.w.len() {
            shell::set_setting(&format!("widget.{}", st.w[i].id), "");
            if st.w[i].on {
                position(i, true, true);
            }
        }
    } else if id >= 10 && ((id - 10) as usize) < st.w.len() {
        let i = (id - 10) as usize;
        let on = !st.w[i].on;
        show(i, on);
        shell::set_setting(&format!("widget.{}.on", st.w[i].id), if on { "1" } else { "0" });
    }
}
unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let st = s();
    let wd = of(h);
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            if let Some(i) = wd {
                if st.w[i].wnd == h {
                    paint(i);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_WINDOWPOSCHANGING => {
            // só nós mexemos na ordem: ficam sempre logo acima da mesa
            if !st.placing {
                let p = lp.0 as *mut WINDOWPOS;
                (*p).flags |= SWP_NOZORDER;
            }
            DefWindowProcW(h, m, wp, lp)
        }
        WM_SETCURSOR => {
            if let Some((esq, topo)) = wd.and_then(canto_do_mouse) {
                SetCursor(LoadCursorW(None, if esq == topo { IDC_SIZENWSE } else { IDC_SIZENESW }).unwrap_or_default());
                return LRESULT(1);
            }
            DefWindowProcW(h, m, wp, lp)
        }
        WM_LBUTTONDOWN => {
            if let Some(i) = wd {
                st.drag = Some(i);
                let _ = GetCursorPos(&mut st.drag_start);
                let mut r = RECT::default();
                let _ = GetWindowRect(st.w[i].wnd, &mut r);
                st.win_start = POINT { x: r.left, y: r.top };
                st.dragging = false;
                let wd = &st.w[i];
                st.canto = canto_do_mouse(i).filter(|_| wd.rc >= 0).map(|(esq, topo)| Canto { esq, topo, tam: tamanho_de(wd), w: wd.w, h: wd.h, rc: wd.rc, row: wd.row });
                SetCapture(h);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if let Some(d) = st.drag {
                if GetCapture() == h {
                    let mut cp = POINT::default();
                    let _ = GetCursorPos(&mut cp);
                    let (dx, dy) = (cp.x - st.drag_start.x, cp.y - st.drag_start.y);
                    // só vira arrastar depois de ~8 px: um clique com a mão tremendo mudava o widget de casa
                    let lim = 8.max(GetSystemMetrics(SM_CXDRAG) * 2);
                    if let Some(c_) = st.canto {
                        if !st.dragging && (dx.abs() > lim || dy.abs() > lim) {
                            st.dragging = true;
                            st.moves.retain(|mv| mv.w != d);
                        }
                        if st.dragging {
                            puxa_canto(d, &c_, dx, dy);
                        }
                        return LRESULT(0);
                    }
                    if !st.dragging && (dx.abs() > lim || dy.abs() > lim) {
                        // começou a arrastar: por cima dos outros, sombra na casa atual
                        st.dragging = true;
                        st.moves.retain(|mv| mv.w != d);
                        place_at_desktop(d);
                        let g = grid_now(st.w[d].wnd);
                        st.casa_antes = st.w.iter().map(|w| (w.rc, w.row)).collect();
                        st.casa_pendente = None;
                        st.target_rc = st.w[d].rc;
                        st.target_row = st.w[d].row;
                        st.w[d].rc = -1; // a casa dele fica livre enquanto arrasta
                        if st.target_rc < 0 {
                            (st.target_rc, st.target_row) = nearest(&g, d, st.win_start);
                        }
                        st.ghost_to = cell_px(&g, &st.w[d], st.target_rc, st.target_row);
                        st.gx = st.ghost_to.x as f64;
                        st.gy = st.ghost_to.y as f64;
                        paint_ghost(d);
                        st.placing = true;
                        let _ = SetWindowPos(st.ghost, st.w[d].back, st.gx as i32, st.gy as i32, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                        st.placing = false;
                        animate(true);
                    }
                    if st.dragging {
                        let p = POINT { x: st.win_start.x + dx, y: st.win_start.y + dy };
                        move_win(d, p.x, p.y);
                        let g = grid_now(st.w[d].wnd);
                        // como no Mac, os outros só abrem espaço quando o cursor para um instante na casa: passando
                        // rápido por cima, cada casa movia todos e eles iam e voltavam (os trancos ao arrastar depressa)
                        let casa = casa_embaixo(&g, d, p);
                        if casa == (st.target_rc, st.target_row) {
                            st.casa_pendente = None;
                        } else if st.casa_pendente.map(|c| c.0) != Some(casa) {
                            st.casa_pendente = Some((casa, anim::now(), p));
                        } else if let Some(c) = st.casa_pendente.as_mut() {
                            c.2 = p;
                        }
                        st.ghost_to = cell_px(&g, &st.w[d], st.target_rc, st.target_row);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            if let Some(d) = st.drag {
                if m == WM_CAPTURECHANGED || GetCapture() == h {
                    st.drag = None;
                    let dragged = st.dragging;
                    st.dragging = false;
                    if m == WM_LBUTTONUP {
                        let _ = ReleaseCapture();
                    }
                    let canto = st.canto.take();
                    if let Some(c_) = canto.filter(|_| dragged) {
                        let t = tamanho_de(&st.w[d]);
                        if t != c_.tam {
                            shell::set_setting(&format!("widget.{}.tam", st.w[d].id), &t.to_string());
                            save_cell(d);
                        }
                        let g = grid_now(st.w[d].wnd);
                        encaixa(d, &g, false); // pego no meio da mola, ele parava fora da casa
                    } else if dragged {
                        // solto antes do instante de espera: a casa embaixo vale assim mesmo
                        if let Some((_, _, p)) = st.casa_pendente.take() {
                            let g = grid_now(st.w[d].wnd);
                            abre_espaco(&g, d, p);
                        }
                        // encaixa na casa com a mola
                        st.w[d].rc = st.target_rc;
                        st.w[d].row = st.target_row;
                        save_cell(d);
                        // os que abriram espaço ficam na casa nova
                        for j in 0..st.w.len() {
                            if j != d && st.casa_antes.get(j).is_some_and(|c| *c != (st.w[j].rc, st.w[j].row)) {
                                save_cell(j);
                            }
                        }
                        let g = grid_now(st.w[d].wnd);
                        let to = cell_px(&g, &st.w[d], st.w[d].rc, st.w[d].row);
                        animate_to(d, to);
                        animate(true);
                    } else if m == WM_LBUTTONUP {
                        click(d);
                    }
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if let Some(i) = wd {
                let mut cp = POINT::default();
                let _ = GetCursorPos(&mut cp);
                menu(Some(i), cp);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}
/// a mesa veio para a frente (Win+D, "mostrar a área de trabalho", clique na mesa): os widgets sobem na hora
unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || h.0.is_null() {
        return;
    }
    if mesa::is_desk_class(&class_of(h)) {
        let _ = PostMessageW(s().timer, WM_WG_DESK, WPARAM(0), LPARAM(0));
    }
}
fn reposition_all() {
    for i in 0..s().w.len() {
        if s().w[i].on {
            position(i, false, false);
            paint(i);
        }
    }
}

unsafe fn foreground_bounds() -> Option<RECT> {
    let window = GetForegroundWindow();
    let mut bounds = RECT::default();
    (!window.0.is_null() && !mesa::is_desk_class(&class_of(window)) && IsWindowVisible(window).as_bool()
        && !IsIconic(window).as_bool() && GetWindowRect(window, &mut bounds).is_ok()).then_some(bounds)
}

unsafe fn covered(window: HWND, foreground: Option<RECT>) -> bool {
    let mut bounds = RECT::default();
    foreground.is_some_and(|r| {
        GetWindowRect(window, &mut bounds).is_ok()
            && r.left <= bounds.left && r.top <= bounds.top && r.right >= bounds.right && r.bottom >= bounds.bottom
    })
}

unsafe fn sync_weather_animation(st: &mut S, foreground: Option<RECT>) {
    if st.timer.0.is_null() {
        return;
    }
    let moving = !st.windows_reduce_motion && !anim::reduce_motion()
        && WX.lock().unwrap().as_ref().is_some_and(|w| w.ok && Sky::from_code(w.code).moves(w.day));
    let visible = if moving {
        st.w.iter().position(|w| w.kind == Kind::Weather && w.on && IsWindowVisible(w.wnd).as_bool() && !covered(w.wnd, foreground))
    } else {
        None
    };
    match (st.weather_animation, visible) {
        (None, Some(i)) => {
            if SetTimer(st.timer, TIMER_WEATHER_MOTION, 40, None) != 0 {
                st.weather_animation = Some((i, Instant::now()));
            }
        }
        (Some(_), None) => {
            let _ = KillTimer(st.timer, TIMER_WEATHER_MOTION);
            st.weather_animation = None;
        }
        _ => {}
    }
}

unsafe extern "system" fn timer_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let st = s();
    match m {
        WM_WG_FRAME => {
            ui::frame_ack(h, WM_WG_FRAME);
            frame();
            LRESULT(0)
        }
        WM_WG_DESK => {
            if st.drag.is_none() && (0..st.w.len()).any(|i| st.w[i].on && below_desktop(i)) {
                for i in 0..st.w.len() {
                    if st.w[i].on {
                        place_at_desktop(i);
                    }
                }
            }
            LRESULT(0)
        }
        WM_WX_READY => {
            sync_weather_animation(st, foreground_bounds());
            for i in 0..st.w.len() {
                if st.w[i].kind == Kind::Weather || st.w[i].kind == Kind::Sun {
                    paint(i);
                }
            }
            if shell::setting("barra_clima", "0") == "1" {
                crate::menubar::render_all(); // o tempo da barra de menus
            }
            LRESULT(0)
        }
        WM_WG_MUSIC => {
            if ilha::tocando(&mut st.musica) {
                if let Some(i) = st.w.iter().position(|w| w.kind == Kind::Music) {
                    paint(i);
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == 1 => {
            let t = GetLocalTime();
            SetTimer(h, 1, 1000 - t.wMilliseconds as u32 + 5, None); // na virada do segundo
            let dark = ui::dark();
            let all = dark != st.dark || t.wMinute as i32 != st.last_minute;
            st.dark = dark;
            st.last_minute = t.wMinute as i32;
            // área de trabalho mudou (a barra de menus reservou a faixa de cima depois, ou o Dock mudou): reposiciona.
            // O Shell muda a área sem avisar todo mundo (os widgets ficavam por cima da barra de menus, 17/11/2026)
            let work = crate::principal::work_area_for(primary());
            if work != st.last_work && st.drag.is_none() && st.moves.is_empty() {
                st.last_work = work;
                reposition_all();
            }
            // ordem das janelas: todo segundo, só pelo primeiro widget ligado (barato: para no primeiro achado)
            let below = (0..st.w.len()).find(|&i| st.w[i].on).is_some_and(below_desktop);
            // a janela da frente cobre o widget inteiro (app maximizado ou em tela cheia): os ponteiros não são vistos,
            // então não pinta a cada segundo; descoberto, o próximo tique pinta tudo
            let frente = foreground_bounds();
            sync_weather_animation(st, frente);
            // Notas e Lembretes: o app gravou (troca o arquivo por um .tmp, a pasta muda de hora): pinta já
            let (mut mud_n, mut mud_l) = (false, false);
            if st.w.iter().any(|w| w.on && w.kind == Kind::Notes) {
                let m = mtime_de(&data_path("Notas"));
                mud_n = m != st.mtime_notas;
                st.mtime_notas = m;
            }
            if st.w.iter().any(|w| w.on && w.kind == Kind::Reminders) {
                let m = mtime_de(&data_path("lembretes.txt"));
                mud_l = m != st.mtime_lembretes;
                st.mtime_lembretes = m;
            }
            for i in 0..st.w.len() {
                if !st.w[i].on {
                    continue;
                }
                // arrastando: o arrastado fica por cima dos outros até soltar. Refazer a ordem aqui punha, um por um, os
                // outros widgets acima dele, e ele passava por trás deles
                if below && st.drag.is_none() {
                    place_at_desktop(i);
                }
                // o digital sem segundos só muda na virada do minuto (all)
                let k = st.w[i].kind;
                if widget_due(k, st.w[i].pending_paint, all, mud_n, mud_l) {
                    st.w[i].pending_paint = covered(st.w[i].wnd, frente);
                    if !st.w[i].pending_paint {
                        paint(i);
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == 2 => {
            fetch();
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TIMER_WEATHER_MOTION => {
            if let Some((i, _)) = st.weather_animation {
                paint_frame(i, false); // Skip repainting the glass and other widgets.
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            reposition_all();
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            st.windows_reduce_motion = weather_sky::windows_reduces_motion();
            sync_weather_animation(st, foreground_bounds());
            if wp.0 as u32 == SPI_SETWORKAREA.0 {
                reposition_all();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}
unsafe extern "system" fn back_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if m == WM_WINDOWPOSCHANGING && !s().placing {
        (*(l.0 as *mut WINDOWPOS)).flags |= SWP_NOZORDER;
    }
    DefWindowProcW(h, m, w_, l)
}
/// "Editar Widgets…" (menu da mesa e da Central): a lista dos widgets para ligar ou desligar, mesmo sem nenhum na tela
pub fn edit_menu(p: POINT) {
    if !s().w.is_empty() {
        menu(None, p);
    }
}
/// Ajustes > Mesa e Dock > Personalizar a Mesa liga/desliga cada widget (widget.<id>.on): segue o arquivo
pub fn settings_changed() {
    let st = s();
    // a cidade do tempo mudou (Tempo > Usar como Meu Local, ou "Editar Local…" do widget): busca já
    let (_, dlat, dlon) = cidade_padrao();
    let place = format!("{},{}", shell::setting("tempoLat", &dlat), shell::setting("tempoLon", &dlon));
    if place != st.last_place {
        let first = st.last_place.is_empty();
        st.last_place = place;
        if !first {
            fetch();
        }
    }
    // as cidades (app Relógio) ou o formato da hora mudaram: os relógios pintam já
    let rel = ["relogioCidades", "relogio_formato", "widget.relogio.cidade", "widget.digital.cidade", "widget.digital.formato"].map(|k| shell::setting(k, "")).join("\n");
    if rel != st.last_rel {
        st.last_rel = rel;
        for i in 0..st.w.len() {
            if matches!(st.w[i].kind, Kind::World | Kind::Clock | Kind::Digital) {
                paint(i);
            }
        }
    }
    for i in 0..st.w.len() {
        if st.w[i].wnd.0.is_null() {
            continue;
        }
        let want = shell::setting(&format!("widget.{}.on", st.w[i].id), padrao_on(st.w[i].kind)) != "0";
        if want != st.w[i].on {
            show(i, want);
        }
    }
    unsafe { sync_weather_animation(st, foreground_bounds()) };
}
/// widget.<id>.on quando a pessoa nunca escolheu: os do Mac ligados; os novos (relógio digital, Lua, Notas,
/// Lembretes, Tocando Agora) desligados
fn padrao_on(k: Kind) -> &'static str {
    if matches!(k, Kind::Digital | Kind::Moon | Kind::Notes | Kind::Reminders | Kind::Music) {
        "0"
    } else {
        "1"
    }
}
fn lista() -> Vec<Widget> {
    vec![
        Widget::new(Kind::Weather, "tempo", "Tempo", MEDIUM, SMALL),
        Widget::new(Kind::Clock, "relogio", "Relógio", SMALL, SMALL),
        Widget::new(Kind::Calendar, "calendario", "Calendário", SMALL, SMALL),
        Widget::new(Kind::World, "mundial", "Relógio Mundial", MEDIUM, SMALL),
        Widget::new(Kind::Sun, "sol", "Nascer do Sol", SMALL, SMALL),
        Widget::new(Kind::Digital, "digital", "Relógio Digital", SMALL, SMALL),
        Widget::new(Kind::Moon, "lua", "Fase da Lua", SMALL, SMALL),
        Widget::new(Kind::Notes, "notas", "Notas", SMALL, SMALL),
        Widget::new(Kind::Reminders, "lembretes", "Lembretes", SMALL, SMALL),
        Widget::new(Kind::Music, "musica", "Tocando Agora", MEDIUM, SMALL),
    ]
}
pub fn create(hi: HINSTANCE) -> bool {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellWidgetFundo"), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellWidget"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(timer_proc), hInstance: hi, lpszClassName: w!("ShellWidgetsRelogio"), ..Default::default() });
        st.timer = CreateWindowExW(WS_EX_TOOLWINDOW, w!("ShellWidgetsRelogio"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, hi, None).unwrap_or_default(); // recebe WM_DISPLAYCHANGE
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellWidgetSombra"), ..Default::default() });
        st.ghost = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT, w!("ShellWidgetSombra"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.ghost_s.hwnd = st.ghost;
        st.menu_owner = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_LAYERED, w!("ShellWidgetsRelogio"), w!(""), WS_POPUP, -32000, -32000, 1, 1, None, None, hi, None).unwrap_or_default();
        let _ = SetLayeredWindowAttributes(st.menu_owner, COLORREF(0), 0, LWA_ALPHA);
        apps::ours().push(st.menu_owner);
        apps::ours().push(st.ghost);
    }
    st.w = lista();
    st.dark = ui::dark();
    st.windows_reduce_motion = weather_sky::windows_reduces_motion();
    load_cache();
    for i in 0..st.w.len() {
        unsafe {
            let mut back = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellWidgetFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            if back.0.is_null() {
                continue;
            }
            let glass = backdrop::attach(back);
            if !glass {
                let _ = DestroyWindow(back);
                back = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellWidgetFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
                let corner = 2u32;
                let _ = DwmSetWindowAttribute(back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
                ui::acrylic(back, if st.dark { 0x60201E1E } else { 0x30F6F6F6 });
            } else {
                let corner = 1u32;
                let _ = DwmSetWindowAttribute(back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
            }
            let none = 0xFFFFFFFEu32;
            let _ = DwmSetWindowAttribute(back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
            let off: i32 = 1;
            let _ = DwmSetWindowAttribute(back, DWMWA_TRANSITIONS_FORCEDISABLED, &off as *const _ as *const _, 4);
            let wnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellWidget"), pc(&wz(st.w[i].name)), WS_POPUP, 0, 0, 10, 10, back, None, hi, None).unwrap_or_default();
            st.w[i].back = back;
            st.w[i].glass = glass;
            if wnd.0.is_null() {
                continue;
            }
            let _ = DwmSetWindowAttribute(wnd, DWMWA_TRANSITIONS_FORCEDISABLED, &off as *const _ as *const _, 4);
            apps::ours().push(wnd);
            apps::ours().push(back);
            st.w[i].wnd = wnd;
            st.w[i].s.hwnd = wnd;
        }
        let t = shell::setting(&format!("widget.{}.tam", st.w[i].id), "");
        if let Some(ch) = t.chars().next() {
            aplica_tamanho(i, ch);
        }
        show(i, shell::setting(&format!("widget.{}.on", st.w[i].id), padrao_on(st.w[i].kind)) != "0");
    }
    unsafe {
        SetTimer(st.timer, 1, 1000, None);
        SetTimer(st.timer, 2, 15 * 60 * 1000, None);
        let _ = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
    }
    settings_changed(); // guarda o lugar atual do tempo
    fetch();
    log!("widgets: {} na mesa (tempo de {})", st.w.len(), city());
    true
}
/// arrastando um widget ou com algum ainda deslizando para a casa: as janelas estão no meio do caminho
pub fn movendo() -> bool {
    let st = s();
    st.drag.is_some() || !st.moves.is_empty()
}
pub fn areas() -> Vec<RECT> {
    s().w
        .iter()
        .filter(|w| w.on && !w.wnd.0.is_null() && unsafe { IsWindowVisible(w.wnd) }.as_bool())
        .map(|w| {
            let mut r = RECT::default();
            unsafe {
                let _ = GetWindowRect(w.wnd, &mut r);
            }
            r
        })
        .collect()
}
/// modo foto: os widgets ligados nas casas guardadas (ajustes.txt, só leitura), com o tempo do tempo.json. O vidro de
/// trás vira um véu translúcido (na foto não há o desfoque do DWM). `todos`: também os desligados.
pub fn foto(tela_w: f32, tela_h: f32, barra_h: f32, dock_h: f32, todos: bool) {
    let st = s();
    let k = ui::foto_scale();
    st.foto_k = k;
    st.foto_work = RECT { left: 0, top: (barra_h * k) as i32, right: (tela_w * k) as i32, bottom: ((tela_h - dock_h) * k) as i32 };
    st.w = lista();
    st.dark = ui::dark();
    if crate::foto::exemplo() {
        *WX.lock().unwrap() = Some(tempo_exemplo());
    } else {
        load_cache();
    }
    for i in 0..st.w.len() {
        let t = shell::setting(&format!("widget.{}.tam", st.w[i].id), "");
        if let Some(ch) = t.chars().next() {
            aplica_tamanho(i, ch);
        }
        st.w[i].on = todos || shell::setting(&format!("widget.{}.on", st.w[i].id), padrao_on(st.w[i].kind)) != "0"; // todos: mesmo os desligados
        if st.w[i].on {
            position(i, false, false);
        }
    }
    if todos || crate::foto::exemplo() {
        // uma faixa de exemplo: a foto não fala com os apps de mídia
        let art = (0..64 * 64u32).flat_map(|p| [(90 + p / 64 * 2) as u8, (60 + p % 64) as u8, 220 - (p / 64) as u8, 255]).collect();
        st.musica = ilha::Tocando { has: true, playing: true, title: if crate::foto::exemplo() { tr("Música de exemplo") } else { tr("Uma música com o nome bem comprido") }, artist: tr("Artista"), art, aw: 64, ah: 64, ..Default::default() };
    }
    let g = grid_now(HWND::default());
    for i in 0..st.w.len() {
        if !st.w[i].on {
            continue;
        }
        let p = cell_px(&g, &st.w[i], st.w[i].rc, st.w[i].row);
        let (ww_, hh_, kind) = (st.w[i].w, st.w[i].h, st.w[i].kind);
        let mut surf = ui::GpuSurface { foto_pos: (p.x as f32, p.y as f32), ..Default::default() };
        let Some(dc) = ui::gpu_begin(&mut surf, (ww_ * k) as i32, (hh_ * k) as i32, k) else { continue };
        unsafe {
            // o vidro de trás (no Shell é o desfoque do DWM): um véu na tinta dele
            let est = ui::icon_style();
            let vidro = (est == "transparente" || est == "tingido") && !backdrop::current().reduce;
            let veu = if st.dark || vidro { c(0.12, 0.12, 0.13, 0.55) } else if matches!(kind, Kind::Clock | Kind::Digital | Kind::Music) { c(0.96, 0.95, 1.0, 0.55) } else { c(1.0, 1.0, 1.0, 0.0) };
            if let Ok(br) = dc.CreateSolidColorBrush(&veu, None) {
                dc.FillRoundedRectangle(&rr(rf(0.0, 0.0, ww_, hh_), widget_radius(), widget_radius()), &br);
            }
            draw_widget(&dc, kind, ww_, hh_, true);
        }
        ui::gpu_end(&mut surf);
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn cidades_do_relogio_mundial() {
        let nomes = |s_: &str| le_cidades(s_).into_iter().map(|c| c.name).collect::<Vec<_>>();
        assert_eq!(nomes("Lisboa|GMT Standard Time;UTC|UTC"), ["Lisboa", "UTC"]);
        assert_eq!(nomes("a|1;b|2;c|3;d|4;e|5").len(), 4);
        assert_eq!(nomes("")[0], "Cupertino"); // lista vazia no app Relógio: as do padrão
    }
    #[test]
    fn formato_da_hora() {
        let t = |h| SYSTEMTIME { wHour: h, wMinute: 5, ..Default::default() };
        assert_eq!(hora_em(&t(14), false, false, false), "14:05");
        assert_eq!(hora_em(&t(14), false, false, true), "2:05");
        assert_eq!(hora_em(&t(0), false, false, true), "12:05");
    }
    #[test]
    fn puxar_pelo_canto() {
        assert_eq!(canto_em(356.0, 170.0, 350.0, 165.0), Some((false, false)));
        assert_eq!(canto_em(356.0, 170.0, 5.0, 165.0), Some((true, false)));
        assert_eq!(canto_em(356.0, 170.0, 350.0, 80.0), None); // na borda, fora do canto
        let t = |k, atual, w_, h| tamanho_perto(k, atual, w_, h, 361.0);
        assert_eq!(t(Kind::Music, 'm', 361.0, 300.0), 'g');
        assert_eq!(t(Kind::Music, 'm', 200.0, 170.0), 'p');
        assert_eq!(t(Kind::Music, 'm', 340.0, 200.0), 'm');
        assert_eq!(t(Kind::Music, 'g', 150.0, 150.0), 'p');
        assert_eq!(t(Kind::Sun, 'm', 400.0, 400.0), 'm'); // o Nascer do Sol não tem o grande
        // médio na coluna 1 da direita, linha 3: o canto oposto fica parado
        let c_ = |esq, topo| Canto { esq, topo, tam: 'm', w: 361.0, h: 170.0, rc: 1, row: 3 };
        assert_eq!(casa_do_canto(&c_(false, false), 'p'), (2, 3));
        assert_eq!(casa_do_canto(&c_(true, false), 'p'), (1, 3));
        assert_eq!(casa_do_canto(&c_(false, true), 'g'), (1, 2));
        assert_eq!(casa_do_canto(&c_(true, true), 'm'), (1, 3));
    }
    #[test]
    fn botoes_do_tocando_agora() {
        for (w_, h) in [(SMALL, SMALL), (MEDIUM, SMALL), (MEDIUM, LARGE)] {
            for (k, p) in botoes_musica(w_, h).0.iter().enumerate() {
                assert_eq!(botao_musica_em(w_, h, p.x, p.y), Some(k));
            }
            assert_eq!(botao_musica_em(w_, h, 30.0, 30.0), None); // na capa
        }
    }
    #[test]
    fn workspace_enter_curves_are_staggered_smooth_and_bounded() {
        let (s0_buf, a0_buf, l0) = workspace_enter_curves(0);
        let (s2_buf, a2_buf, l2) = workspace_enter_curves(2);
        let (s5_buf, a5_buf, l5) = workspace_enter_curves(5);
        let (s9_buf, a9_buf, l9) = workspace_enter_curves(9);
        let (s0, a0) = (&s0_buf[..l0], &a0_buf[..l0]);
        let (s2, a2) = (&s2_buf[..l2], &a2_buf[..l2]);
        let (s5, a5) = (&s5_buf[..l5], &a5_buf[..l5]);
        let (s9, a9) = (&s9_buf[..l9], &a9_buf[..l9]);
        assert_eq!(s0.len(), a0.len());
        assert_eq!(s0.first().copied(), Some(0.85));
        assert_eq!(a0.first().copied(), Some(0.0));
        assert_eq!(s0.last().copied(), Some(1.0));
        assert_eq!(a0.last().copied(), Some(1.0));
        assert!(s0.iter().copied().fold(0.0f32, f32::max) <= 1.025);
        assert!(a0.windows(2).all(|w| w[1] >= w[0]));
        assert_eq!(s2.len(), s0.len() + 6);
        assert_eq!(a2[..6], [0.0; 6]);
        assert_eq!(s5, s9);
        assert_eq!(a5, a9);
    }
}
