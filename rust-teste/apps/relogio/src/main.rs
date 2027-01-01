//! Relógio (src\relogio\main.cpp): Relógio Mundial, Alarmes, Cronômetro e Timer.
//! Dados em %APPDATA%\Shell\relogio.txt (o mesmo arquivo; quem toca os alarmes é o Shell).
#![windows_subsystem = "windows"]

use std::f64::consts::PI;

use comum::app2d::{self, *};
use comum::cidades::CIDADES as CITIES;
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Globalization::{GetTimeFormatEx, TIME_NOSECONDS};
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use comum::windows::Win32::Media::Audio::*;
use comum::windows::Win32::System::LibraryLoader::*;
use comum::windows::Win32::System::SystemInformation::*;
use comum::windows::Win32::System::Time::*;
use comum::windows::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL, WM_MOUSELEAVE};
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

mod timer;
use timer::{Preset, State as TimerState, Timer, Tone, Unit};

static MAPA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mapa.bin"));
const MAPA_W: u32 = 768;
const MAPA_H: u32 = 375;
const MAPA_LAT_BAIXO: f64 = -85.957;

const WM_FIELDLOST: u32 = WM_APP + 77;
const WM_CITYFOUND: u32 = WM_APP + 8;

const COORDS: [(f64, f64); 34] = [
    (-23.55, -46.63), (-22.91, -43.17), (-3.12, -60.02), (-3.73, -38.53), (38.72, -9.14), (51.51, -0.13), (48.86, 2.35),
    (52.52, 13.40), (40.42, -3.70), (41.90, 12.50), (37.98, 23.73), (41.01, 28.98), (55.76, 37.62), (25.20, 55.27), (19.08, 72.88),
    (1.35, 103.82), (39.90, 116.41), (35.68, 139.69), (37.57, 126.98), (-33.87, 151.21), (-36.85, 174.76), (21.31, -157.86),
    (34.05, -118.24), (39.74, -104.99), (41.88, -87.63), (40.71, -74.01), (19.43, -99.13), (4.71, -74.07), (-34.60, -58.38),
    (-33.45, -70.67), (-26.20, 28.05), (30.04, 31.24), (-1.29, 36.82), (51.48, 0.0),
];
const CUSTOM0: i32 = 1000;

#[derive(Clone)]
struct Custom {
    name: String,
    tz: String,
}
#[derive(Clone)]
struct Alarm {
    id: i32,
    hh: i32,
    mm: i32,
    on: bool,
    label: String,
    days: i32,
}

#[derive(Clone, Copy, PartialEq)]
enum H {
    Tab,
    Add,
    World,
    Alarm,
    AlarmTime,
    Switch,
    SwA,
    SwB,
    TmAdd,
    TmBack,
    TmEdit,
    TmName,
    TmSound,
    TmStart,
    TmToggle,
    TmCancel,
    TmRepeat,
    TmFocus,
}
impl H {
    fn timer(self) -> bool {
        matches!(self, Self::TmAdd | Self::TmBack | Self::TmEdit | Self::TmName | Self::TmSound | Self::TmStart | Self::TmToggle | Self::TmCancel | Self::TmRepeat | Self::TmFocus)
    }
}
#[derive(Clone, Copy)]
struct Hit {
    kind: H,
    arg: i32,
    r: RectF,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum TimerView {
    #[default]
    Compose,
    All,
    Detail(i32),
}

#[derive(Default)]
struct App {
    tb: f32,
    tab: i32,
    custom: Vec<Custom>,
    world: Vec<i32>,
    tz_cache: Vec<(String, DYNAMIC_TIME_ZONE_INFORMATION)>,
    tz_missing: Vec<String>,
    alarms: Vec<Alarm>,
    next_id: i32,
    file: std::path::PathBuf,
    /// a data do arquivo lido; None = ainda não deu para ler (e então não se grava por cima dele)
    lido_em: Option<Option<std::time::SystemTime>>,
    sw_run: bool,
    sw_start: u64,
    sw_acc: u64,
    laps: Vec<u64>,
    tm_preset: Preset,
    timers: Vec<Timer>,
    tm_recent: Vec<Preset>,
    tm_next_id: i32,
    tm_invalid: Option<Unit>,
    tm_view: TimerView,
    tm_editing: Option<Unit>,
    tm_hover: Option<(H, i32)>,
    tm_scroll: f32,
    tm_scroll_max: f32,
    hits: Vec<Hit>,
    map: Option<(usize, ID2D1Bitmap)>,
    tf: Vec<IDWriteTextFormat>,
    last_alarm_min: i32,
    tick_n: u32,
}
static A: Global<Option<App>> = Global::new(None);
fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}
// índices em a().tf
const SEG: usize = 0;
const BIG: usize = 1;
const BIGR: usize = 2;
const HUGE: usize = 3;
const ROW: usize = 4;
const SUB: usize = 5;
const BTN: usize = 6;
const ICON: usize = 7;
const MONO: usize = 8;
const CITYB: usize = 9;
const CITYT: usize = 10;
const DIAL: usize = 11;
const CARD: usize = 12;
const CARDSUB: usize = 13;
const CARDSUBL: usize = 14;
const TIMER_INPUT: usize = 15;
const TIMER_DIAL: usize = 16;
const TIMER_INPUT_SMALL: usize = 17;
const TIMER_INPUT_MEDIUM: usize = 18;
const TIMER_NAME: usize = 19;
fn tf(i: usize) -> &'static IDWriteTextFormat {
    &a().tf[i]
}

fn city_tz(i: i32) -> String {
    if i >= CUSTOM0 {
        a().custom[(i - CUSTOM0) as usize].tz.clone()
    } else {
        CITIES[i as usize].1.into()
    }
}
fn city_name(i: i32) -> String {
    if i >= CUSTOM0 {
        a().custom[(i - CUSTOM0) as usize].name.clone()
    } else {
        tr(CITIES[i as usize].0)
    }
}
fn tz_info(nome: &str) -> Option<DYNAMIC_TIME_ZONE_INFORMATION> {
    if let Some((_, d)) = a().tz_cache.iter().find(|c| c.0 == nome) {
        return Some(*d);
    }
    if a().tz_missing.iter().any(|m| m == nome) {
        return None;
    }
    let mut k = 0;
    loop {
        let mut d = DYNAMIC_TIME_ZONE_INFORMATION::default();
        if unsafe { EnumDynamicTimeZoneInformation(k, &mut d) } != 0 {
            break;
        }
        if from_w(&d.TimeZoneKeyName) == nome {
            a().tz_cache.push((nome.into(), d));
            return Some(d);
        }
        k += 1;
    }
    a().tz_missing.push(nome.into());
    None
}
fn city_time(i: i32) -> Option<SYSTEMTIME> {
    let d = tz_info(&city_tz(i))?;
    unsafe {
        let utc = comum::util::agora_utc();
        let mut out = SYSTEMTIME::default();
        SystemTimeToTzSpecificLocalTimeEx(Some(&d), &utc, &mut out).ok()?;
        Some(out)
    }
}
fn ft(st: &SYSTEMTIME) -> i64 {
    let mut f = FILETIME::default();
    unsafe {
        let _ = SystemTimeToFileTime(st, &mut f);
    }
    ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64
}

fn data_do_arquivo() -> Option<std::time::SystemTime> {
    std::fs::metadata(&a().file).and_then(|m| m.modified()).ok()
}
fn save() {
    let a = a();
    if a.lido_em.is_none() {
        return;
    }
    let mut out = vec!["# Relógio do WacOS: W = cidade do Relógio Mundial, C = cidade própria (nome, fuso do Windows), A = alarme (id, hora, minuto, ligado, nome, dias)".to_string()];
    for c in &a.custom {
        out.push(format!("C\t{}\t{}", esc(&c.name), c.tz));
    }
    for i in &a.world {
        out.push(format!("W\t{i}"));
    }
    for x in &a.alarms {
        out.push(format!("A\t{}\t{}\t{}\t{}\t{}\t{}", x.id, x.hh, x.mm, if x.on { 1 } else { 0 }, esc(&x.label), x.days));
    }
    write_lines(&a.file, &out);
    a.lido_em = Some(data_do_arquivo());
}
/// o widget Relógio Mundial da mesa mostra as 4 primeiras cidades daqui (relogioCidades=Nome|fuso;...)
fn grava_widget() {
    let v: Vec<String> = a()
        .world
        .iter()
        .take(4)
        .map(|&i| {
            // as da lista vão em português: o widget traduz
            let nome = if i >= CUSTOM0 { city_name(i).replace(['|', ';', '\r', '\n'], " ") } else { CITIES[i as usize].0.to_string() };
            format!("{nome}|{}", city_tz(i))
        })
        .collect();
    set_app_setting("relogioCidades", &v.join(";"));
}
fn load() {
    let a = a();
    let em = data_do_arquivo();
    let Ok(lines) = read_store(&a.file, true) else { return };
    a.lido_em = Some(em);
    a.world.clear();
    a.alarms.clear();
    a.custom.clear();
    let mut any = false;
    for l in &lines {
        let f = split(l);
        if f.len() >= 3 && f[0] == "C" {
            a.custom.push(Custom { name: unesc(&f[1]), tz: f[2].clone() });
        }
    }
    for l in &lines {
        let f = split(l);
        let n = |i: usize| f[i].parse::<i32>().unwrap_or(0);
        if f.len() >= 2 && f[0] == "W" {
            let i = n(1);
            if (0..CITIES.len() as i32).contains(&i) || (i >= CUSTOM0 && ((i - CUSTOM0) as usize) < a.custom.len()) {
                a.world.push(i);
            }
            any = true;
        } else if f.len() >= 7 && f[0] == "A" {
            a.alarms.push(Alarm { id: n(1), hh: n(2), mm: n(3), on: f[4] == "1", label: unesc(&f[5]), days: n(6) });
        }
    }
    if !any && a.world.is_empty() {
        a.world = vec![0, 5, 25, 17];
    }
    for x in &a.alarms {
        a.next_id = a.next_id.max(x.id + 1);
    }
}

fn tick64() -> u64 {
    unsafe { GetTickCount64() }
}
fn sw_now() -> u64 {
    a().sw_acc + if a().sw_run { tick64() - a().sw_start } else { 0 }
}
fn fmt_time(ms: u64, cs: bool) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else if cs {
        format!("{:02}:{:02},{:02}", s / 60, s % 60, ms / 10 % 100)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}
fn duration_text(s: u32) -> String {
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn timer_field_value(h: HWND) -> String {
    let mut buf = [0u16; 32];
    let len = unsafe { GetWindowTextW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..len])
}

extern "system" fn timer_field_sub(h: HWND, m: u32, w_: WPARAM, l: LPARAM, id: usize, data: usize) -> LRESULT {
    unsafe {
        if m == WM_KEYDOWN && (w_.0 == VK_UP.0 as usize || w_.0 == VK_DOWN.0 as usize) {
            let unit = Unit::ALL[data];
            let total = a().tm_preset.seconds;
            let total = unit.replace(total, &timer_field_value(h)).unwrap_or(total);
            let step = if w_.0 == VK_UP.0 as usize { 1 } else { -1 };
            let value = format!("{:02}", unit.value(unit.step(total, step)));
            let _ = SetWindowTextW(h, pc(&wz(&value)));
            SendMessageW(h, EM_SETSEL, WPARAM(0), LPARAM(-1));
            invalidate();
            return LRESULT(0);
        }
        if m == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(h, Some(timer_field_sub), id);
        }
        let result = DefSubclassProc(h, m, w_, l);
        if m == WM_KEYUP {
            invalidate();
        }
        result
    }
}

fn edit_duration(unit: Unit) {
    let value = format!("{:02}", unit.value(a().tm_preset.seconds));
    // Keep the native edit control for focus and keyboard input. Draw its value in place with DirectWrite.
    let pixel = 1.0 / sc();
    field_open(rf(0.0, 0.0, pixel, pixel), &value, pixel, false, move |value, key| {
        a().tm_editing = None;
        if key == VK_ESCAPE.0 as i32 {
            return;
        }
        let app = a();
        let full_duration = value.contains(':');
        let seconds = if full_duration { timer::parse_duration(&value) } else { unit.replace(app.tm_preset.seconds, &value) };
        if let Some(seconds) = seconds {
            app.tm_preset.seconds = seconds;
            if full_duration || app.tm_invalid == Some(unit) {
                app.tm_invalid = None;
            }
        } else {
            app.tm_invalid = Some(unit);
        }
    });
    let h = app2d::s().field.h;
    if !h.0.is_null() {
        a().tm_editing = Some(unit);
        unsafe { let _ = SetWindowSubclass(h, Some(timer_field_sub), 1, unit as usize); }
    }
}

fn timer_preset(id: i32) -> Option<&'static mut Preset> {
    let app = a();
    if id == 0 {
        Some(&mut app.tm_preset)
    } else {
        app.timers.iter_mut().find(|timer| timer.id == id).map(|timer| &mut timer.preset)
    }
}

fn edit_timer_name(id: i32, r: RectF) {
    let Some(preset) = timer_preset(id) else { return };
    let value = preset.name.clone();
    field_open(rf(r.left + 11.0, r.top, r.right - 11.0, r.bottom), &value, 12.0, false, move |value, key| {
        if key != VK_ESCAPE.0 as i32 {
            if let Some(preset) = timer_preset(id) {
                preset.name = value.trim().chars().take(100).collect();
            }
        }
    });
}

fn tone_label(tone: Tone) -> String {
    match tone {
        Tone::Default => tr("Padrão"),
        Tone::Chime => tr_pick("Notificações", "Notifications"),
        Tone::Silent => tr_pick("Nenhum", "None"),
        Tone::Installed(name) => name.into(),
    }
}

fn preset_label(preset: &Preset) -> String {
    let duration = duration_text(preset.seconds);
    if preset.name.is_empty() { duration } else { format!("{} · {duration}", preset.name) }
}

fn timer_sound_dir() -> std::path::PathBuf {
    install_dir().join("sons").join("mac")
}

fn timer_sound_menu(id: i32, r: RectF) {
    let Some(preset) = timer_preset(id) else { return };
    let current = preset.tone;
    let sounds = timer_sound_dir();
    let mut tones = Tone::SYSTEM.to_vec();
    tones.extend(timer::INSTALLED_TONES.into_iter().filter(|name| sounds.join(format!("{name}.wav")).is_file()).map(Tone::Installed));
    let scale = sc();
    let scr = to_screen(wnd(), (r.left * scale) as i32, (r.bottom * scale) as i32);
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for (i, &tone) in tones.iter().enumerate() {
            if i == Tone::SYSTEM.len() {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            append_menu(menu, MF_STRING | if tone == current { MF_CHECKED } else { MF_UNCHECKED }, i + 1, &tone_label(tone));
        }
        let choice = TrackPopupMenu(menu, TPM_RETURNCMD, scr.x, scr.y, 0, wnd(), None).0;
        let _ = DestroyMenu(menu);
        if choice > 0 {
            if let (Some(tone), Some(preset)) = (tones.get(choice as usize - 1), timer_preset(id)) {
                preset.tone = *tone;
            }
        }
    }
}

fn load_recent_timers() {
    let path = a().file.with_extension("timers.txt");
    a().tm_recent = read_lines(&path).iter().filter_map(|line| {
        let mut fields = line.splitn(3, '\t');
        let seconds = fields.next()?.parse().ok()?;
        if !(1..=timer::MAX_SECONDS).contains(&seconds) {
            return None;
        }
        let tone = Tone::from_key(fields.next()?).unwrap_or_default();
        Some(Preset { seconds, tone, name: unesc(fields.next()?) })
    }).take(timer::RECENT_LIMIT).collect();
}

fn start_timer(preset: Preset) {
    let now = tick64();
    let app = a();
    app.tm_next_id += 1;
    app.timers.insert(0, Timer::new(app.tm_next_id, preset.clone(), now));
    app.tm_view = TimerView::All;
    app.tm_scroll = 0.0;
    timer::remember(&mut app.tm_recent, preset);
    let lines: Vec<String> = app.tm_recent.iter().map(|p| format!("{}\t{}\t{}", p.seconds, p.tone.key(), esc(&p.name))).collect();
    write_lines(&app.file.with_extension("timers.txt"), &lines);
}

/// um timer pedido de fora (0 = nenhum)
fn timer_pedido(segundos: u32) {
    if (1..=timer::MAX_SECONDS).contains(&segundos) {
        start_timer(Preset { seconds: segundos, ..Default::default() });
    }
}

fn show_timer(view: TimerView) {
    let app = a();
    app.tm_view = view;
    app.tm_scroll = 0.0;
    app.tm_hover = None;
}

fn timer_quick_menu(r: RectF) {
    let scale = sc();
    let scr = to_screen(wnd(), (r.right * scale) as i32, (r.bottom * scale) as i32);
    let recent = a().tm_recent.clone();
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        append_menu(menu, MF_STRING, 1, &format!("{}…", tr("Criar")));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        append_menu(menu, MF_GRAYED, 0, &tr_pick("Duração", "Duration"));
        for (i, minutes) in timer::PRESET_MINUTES.into_iter().enumerate() {
            let label = if minutes == 60 { tr("{h} h").replace("{h}", "1") } else { tr("{m} min").replace("{m}", &minutes.to_string()) };
            append_menu(menu, MF_STRING, 10 + i, &label);
        }
        if !recent.is_empty() {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            append_menu(menu, MF_GRAYED, 0, &tr("Recentes"));
            for (i, preset) in recent.iter().enumerate() {
                append_menu(menu, MF_STRING, 100 + i, &preset_label(preset).replace('&', "&&"));
            }
        }
        let choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTALIGN, scr.x, scr.y, 0, wnd(), None).0;
        let _ = DestroyMenu(menu);
        match choice {
            1 => show_timer(TimerView::Compose),
            10..=99 => {
                if let Some(minutes) = timer::PRESET_MINUTES.get(choice as usize - 10) {
                    start_timer(Preset { seconds: minutes * 60, ..Default::default() });
                }
            }
            100.. => {
                if let Some(preset) = recent.get(choice as usize - 100).cloned() {
                    start_timer(preset);
                }
            }
            _ => {}
        }
    }
}

fn hit(kind: H, arg: i32, r: RectF) {
    a().hits.push(Hit { kind, arg, r });
}
fn button(r: RectF, t: &str, bg: Cor, fg: Cor, kind: H, arg: i32) {
    comum::kit::Botao::novo(r, t, comum::kit::Papel::Cores { fundo: bg, texto: fg }).raio((r.bottom - r.top) / 2.0).tamanho(15.0).desenhar();
    hit(kind, arg, r);
}

fn map_bitmap() -> Option<ID2D1Bitmap> {
    let rt_id = app2d::rt().as_raw() as usize;
    if let Some((id, b)) = &a().map {
        if *id == rt_id {
            return Some(b.clone());
        }
    }
    let mut px = vec![0u8; (MAPA_W * MAPA_H * 4) as usize];
    for y in 0..MAPA_H {
        for x in 0..MAPA_W {
            if MAPA[(y * (MAPA_W / 8) + x / 8) as usize] & (0x80 >> (x % 8)) != 0 {
                let p = ((y * MAPA_W + x) * 4) as usize;
                px[p] = 63;
                px[p + 1] = 63;
                px[p + 2] = 63;
                px[p + 3] = 255;
            }
        }
    }
    let bp = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 0.0, dpiY: 0.0 };
    let b = unsafe { app2d::rt().CreateBitmap(D2D_SIZE_U { width: MAPA_W, height: MAPA_H }, Some(px.as_ptr() as *const _), MAPA_W * 4, &bp).ok()? };
    a().map = Some((rt_id, b.clone()));
    Some(b)
}

fn dia_do_ano(u: &SYSTEMTIME) -> f64 {
    let j = SYSTEMTIME { wYear: u.wYear, wMonth: 1, wDay: 1, ..Default::default() };
    (ft(u) - ft(&j)) as f64 / 864e9
}
fn sub_solar() -> (f64, f64) {
    let u = comum::util::agora_utc();
    let day = dia_do_ano(&u);
    let decl = 23.44 * (2.0 * PI * (284.0 + day) / 365.0).sin();
    let h = u.wHour as f64 + u.wMinute as f64 / 60.0 + u.wSecond as f64 / 3600.0;
    (decl, -15.0 * (h - 12.0))
}
fn sun_times(lat: f64, lon: f64, off_h: f64) -> Option<(f64, f64)> {
    let u = comum::util::agora_utc();
    let n = dia_do_ano(&u) + 1.0;
    let decl = 23.44 * (2.0 * PI * (284.0 + n) / 365.0).sin() * PI / 180.0;
    let b = 2.0 * PI * (n - 81.0) / 364.0;
    let eot = 9.87 * (2.0 * b).sin() - 7.53 * b.cos() - 1.5 * b.sin();
    let c = ((-0.83 * PI / 180.0).sin() - (lat * PI / 180.0).sin() * decl.sin()) / ((lat * PI / 180.0).cos() * decl.cos());
    if !(-1.0..=1.0).contains(&c) {
        return None;
    }
    let h0 = c.acos() * 180.0 / PI / 15.0;
    let noon = 12.0 - lon / 15.0 - eot / 60.0 + off_h;
    Some(((noon - h0 + 48.0) % 24.0, (noon + h0 + 48.0) % 24.0))
}
fn diff_texto(t: &SYSTEMTIME, here: &SYSTEMTIME) -> (String, String) {
    let diff_min = (ft(t) - ft(here)) / 600000000;
    let dh = (diff_min + if diff_min >= 0 { 15 } else { -15 }) / 30;
    let day = if t.wDay == here.wDay {
        tr("Hoje")
    } else if diff_min > 0 {
        tr("Amanhã")
    } else {
        tr("Ontem")
    };
    let off = if dh == 0 {
        String::new()
    } else if dh % 2 != 0 {
        format!(", {}", comum::tempodetela::horas_min(format!("{:+}", dh / 2), 30))
    } else {
        format!(", {}", comum::tempodetela::horas(format!("{:+}", dh / 2)))
    };
    (day, off)
}

fn paint_world_golden(sz: D2D_SIZE_F, dark: bool) {
    let map_h = sz.width * MAPA_H as f32 / MAPA_W as f32;
    let top = a().tb;
    fill(rf(0.0, top, sz.width, top + map_h), rgb(0, 0, 0, 1.0), 0.0);
    unsafe {
        if let Some(b) = map_bitmap() {
            app2d::rt().DrawBitmap(&b, Some(&rf(0.0, top, sz.width, top + map_h)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
    }
    let xf = |lon: f64| ((lon + 180.0) / 360.0 * sz.width as f64) as f32;
    let yf = |lat: f64| (top as f64 + (90.0 - lat) / (90.0 - MAPA_LAT_BAIXO) * map_h as f64) as f32;
    for k in 1..24 {
        let x = k as f32 * sz.width / 24.0;
        fill(rf(x, top, x + 0.5, top + map_h), rgb(255, 255, 255, 0.06), 0.0);
    }
    let (mut decl, slon) = sub_solar();
    if decl.abs() < 0.1 {
        decl = if decl < 0.0 { -0.1 } else { 0.1 };
    }
    unsafe {
        if let (Ok(g), Ok(line)) = (d2d().CreatePathGeometry(), d2d().CreatePathGeometry()) {
            if let (Ok(s), Ok(ls)) = (g.Open(), line.Open()) {
                let north_lit = decl > 0.0;
                let edge = if north_lit { top + map_h } else { top };
                let n = 180;
                for i in 0..=n {
                    let lon = -180.0 + 360.0 * i as f64 / n as f64;
                    let hh = (lon - slon) * PI / 180.0;
                    let lat = (-hh.cos() / (decl * PI / 180.0).tan()).atan() * 180.0 / PI;
                    let p = pt(xf(lon), yf(lat).clamp(top, top + map_h));
                    if i == 0 {
                        s.BeginFigure(pt(p.x, edge), D2D1_FIGURE_BEGIN_FILLED);
                        ls.BeginFigure(p, D2D1_FIGURE_BEGIN_HOLLOW);
                    }
                    s.AddLine(p);
                    if i > 0 {
                        ls.AddLine(p);
                    }
                }
                s.AddLine(pt(sz.width, edge));
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
                ls.EndFigure(D2D1_FIGURE_END_OPEN);
                let _ = s.Close();
                let _ = ls.Close();
                push_clip(rf(0.0, top, sz.width, top + map_h));
                br().SetColor(&rgb(0, 0, 0, 0.6));
                app2d::rt().FillGeometry(&g, br(), None);
                br().SetColor(&rgb(255, 255, 255, 0.55));
                app2d::rt().DrawGeometry(&line, br(), 1.0, None);
                pop_clip();
            }
        }
    }
    let world = a().world.clone();
    for &i in &world {
        if i < 0 || i as usize >= COORDS.len() {
            continue;
        }
        let Some(t) = city_time(i) else { continue };
        let (x, y) = (xf(COORDS[i as usize].1), yf(COORDS[i as usize].0));
        circle(pt(x, y), 4.2, rgb(255, 255, 255, 0.9), true, 1.5);
        circle(pt(x, y), 3.2, rgb(255, 149, 0, 1.0), true, 1.5);
        text(&city_name(i), tf(CITYB), rf(x + 7.0, y - 9.0, x + 160.0, y + 5.0), rgb(255, 255, 255, 1.0));
        text(&format!("{}:{:02}", t.wHour, t.wMinute), tf(CITYT), rf(x + 7.0, y + 4.0, x + 160.0, y + 15.0), rgb(255, 255, 255, 0.85));
    }
    let here = local_now();
    let cy0 = top + map_h + 14.0;
    for (k, &i) in world.iter().enumerate() {
        let Some(t) = city_time(i) else { continue };
        let x0 = 14.0 + k as f32 * 184.0;
        if x0 + 170.0 > sz.width {
            break;
        }
        let card = rf(x0, cy0, x0 + 170.0, cy0 + 196.0);
        fill(card, if dark { rgb(255, 255, 255, 0.08) } else { rgb(0, 0, 0, 0.05) }, 12.0);
        let day = t.wHour >= 6 && t.wHour < 18;
        let c = pt(x0 + 85.0, cy0 + 72.0);
        circle(c, 55.0, if day { rgb(255, 255, 255, 1.0) } else { rgb(0, 0, 0, 1.0) }, true, 1.5);
        if !day {
            circle(c, 55.0, rgb(255, 255, 255, 0.25), false, 0.75);
        }
        let ink = if day { rgb(0, 0, 0, 1.0) } else { rgb(255, 255, 255, 1.0) };
        for n in 1..=12 {
            let an = n as f64 * PI / 6.0;
            let (nx, ny) = (c.x + an.sin() as f32 * 43.0, c.y - an.cos() as f32 * 43.0);
            text(&n.to_string(), tf(DIAL), rf(nx - 10.0, ny - 8.0, nx + 10.0, ny + 8.0), ink);
        }
        let hm = (t.wHour as f64 % 12.0 + t.wMinute as f64 / 60.0) * PI / 6.0;
        let mm = (t.wMinute as f64 + t.wSecond as f64 / 60.0) * PI / 30.0;
        let ss = t.wSecond as f64 * PI / 30.0;
        let ponta = |a_: f64, r: f32| pt(c.x + a_.sin() as f32 * r, c.y - a_.cos() as f32 * r);
        line(c, ponta(hm, 26.0), ink, 3.2);
        line(c, ponta(mm, 40.0), ink, 2.4);
        line(pt(c.x - ss.sin() as f32 * 8.0, c.y + ss.cos() as f32 * 8.0), ponta(ss, 46.0), rgb(255, 149, 0, 1.0), 1.0);
        circle(c, 3.0, rgb(255, 149, 0, 1.0), true, 1.5);
        circle(c, 1.4, if day { rgb(255, 255, 255, 1.0) } else { rgb(0, 0, 0, 1.0) }, true, 1.5);
        let txt = if dark { rgb(245, 245, 247, 1.0) } else { rgb(29, 29, 31, 1.0) };
        let gray = if dark { rgb(152, 152, 157, 1.0) } else { rgb(134, 134, 139, 1.0) };
        text(&format!("{}, {}:{:02}", city_name(i), t.wHour, t.wMinute), tf(CARD), rf(x0 + 6.0, cy0 + 136.0, x0 + 164.0, cy0 + 154.0), txt);
        let (d, off) = diff_texto(&t, &here);
        text(&(d + &off), tf(CARDSUB), rf(x0 + 6.0, cy0 + 154.0, x0 + 164.0, cy0 + 170.0), gray);
        // nascer e pôr do sol
        let ut = comum::util::agora_utc();
        let off_h = ((ft(&t) - ft(&ut)) as f64 / 36e9 * 4.0).round() / 4.0;
        if (i as usize) < COORDS.len() {
            if let Some((rise, set)) = sun_times(COORDS[i as usize].0, COORDS[i as usize].1, off_h) {
                let hm2 = |h: f64| {
                    let m = ((h * 60.0).round() as i64).rem_euclid(1440);
                    format!("{}:{:02}", m / 60, m % 60)
                };
                let (a1, a2) = (hm2(rise), hm2(set));
                let (w1, w2) = (text_w(tf(CARDSUB), &a1), text_w(tf(CARDSUB), &a2));
                let (gap, iw) = (14.0, 12.0);
                let total = iw + 3.0 + w1 + gap + iw + 3.0 + w2;
                let sx = x0 + 85.0 - total / 2.0;
                let yy = cy0 + 178.0;
                let sun = |x: f32, up: bool| unsafe {
                    br().SetColor(&gray);
                    let r = app2d::rt();
                    r.DrawLine(pt(x, yy + 4.0), pt(x + iw, yy + 4.0), br(), 1.1, None);
                    push_clip(rf(x - 1.0, yy - 1.0, x + iw + 1.0, yy + 4.0));
                    r.DrawEllipse(&ell(pt(x + iw / 2.0, yy + 4.0), 3.0, 3.0), br(), 1.1, None);
                    pop_clip();
                    let (ax, ay0, ay1) = (x + iw / 2.0, yy - 4.5, yy - 1.0);
                    if up {
                        draw_strokes(r, br(), &[(pt(ax, ay1), pt(ax, ay0)), (pt(ax - 1.8, ay0 + 1.8), pt(ax, ay0)), (pt(ax + 1.8, ay0 + 1.8), pt(ax, ay0))], 1.0, None);
                    } else {
                        draw_strokes(r, br(), &[(pt(ax, ay0), pt(ax, ay1)), (pt(ax - 1.8, ay1 - 1.8), pt(ax, ay1)), (pt(ax + 1.8, ay1 - 1.8), pt(ax, ay1))], 1.0, None);
                    }
                };
                sun(sx, true);
                text(&a1, tf(CARDSUBL), rf(sx + iw + 3.0, yy - 8.0, sx + iw + 3.0 + w1 + 2.0, yy + 8.0), gray);
                let sx2 = sx + iw + 3.0 + w1 + gap;
                sun(sx2, false);
                text(&a2, tf(CARDSUBL), rf(sx2 + iw + 3.0, yy - 8.0, sx2 + iw + 3.0 + w2 + 2.0, yy + 8.0), gray);
            }
        }
        hit(H::World, k as i32, card);
    }
}

const TABS: [&str; 4] = ["Relógio Mundial", "Alarmes", "Cronômetro", "Timer"];

/// semaforos_direita=1 (Ajustes > Experimental > Botões da janela à direita): a WacOSWindow.dll põe os três botões no
/// canto DIREITO da barra unificada, nos primeiros 84 pt. O que a barra ancora à direita recua essa faixa, senão fica
/// por baixo deles (o clique também seria dos botões)
fn recuo_dir() -> f32 {
    if comum::semaforo::direita() {
        84.0
    } else {
        0.0
    }
}

fn paint_tabs_golden(sz: D2D_SIZE_F, dark: bool) {
    let txt = if dark { rgb(245, 245, 247, 1.0) } else { rgb(29, 29, 31, 1.0) };
    let mut ws = [0f32; 4];
    let mut total = 8.0;
    for i in 0..4 {
        ws[i] = text_w(tf(SEG), &tr(TABS[i])) + 34.0;
        total += ws[i];
    }
    if a().tab == 3 && total > (sz.width - 208.0).max(134.0) {
        let usable = (sz.width - 208.0).max(134.0);
        for width in &mut ws {
            *width *= (usable - 8.0) / (total - 8.0);
        }
        total = usable;
    }
    let seg = rf(sz.width / 2.0 - total / 2.0, 10.0, sz.width / 2.0 + total / 2.0, 42.0);
    glass_button(seg, dark, false);
    bar_button(seg);
    let mut x = seg.left + 4.0;
    let mut sel_r = None;
    for i in 0..4 {
        if a().tab == i as i32 {
            sel_r = Some(rf(x, seg.top + 3.0, x + ws[i], seg.bottom - 3.0));
        }
        x += ws[i];
    }
    if let Some(r) = sel_r {
        comum::kit::destaque_animado(0xC10C, r, if dark { rgb(255, 255, 255, 0.14) } else { rgb(0, 0, 0, 0.08) }, 13.0);
    }
    let mut x = seg.left + 4.0;
    for i in 0..4 {
        let r = rf(x, seg.top + 3.0, x + ws[i], seg.bottom - 3.0);
        text(&tr(TABS[i]), tf(SEG), r, txt);
        hit(H::Tab, i as i32, r);
        x += ws[i];
    }
    if a().tab <= 1 {
        let d = recuo_dir();
        let add = rf(sz.width - 8.0 - 36.0 - d, 8.0, sz.width - 8.0 - d, 44.0);
        glass_button(add, dark, false);
        icon_plus(pt((add.left + add.right) / 2.0, 26.0), txt, 7.0);
        hit(H::Add, 0, add);
        bar_button(add);
    }
}

fn paint_timer_toolbar(sz: D2D_SIZE_F, dark: bool, glass: bool, txt: Cor, neutro: Cor) {
    let add = rf(sz.width - 44.0, 8.0, sz.width - 8.0, 44.0);
    let back_x = if glass { 60.0 } else { 12.0 };
    let back = rf(back_x, 8.0, back_x + 36.0, 44.0);
    let back_enabled = a().tm_view != TimerView::All && !a().timers.is_empty();
    for (kind, r) in [(H::TmAdd, add), (H::TmBack, back)] {
        if kind == H::TmBack && !back_enabled {
            continue;
        }
        let hover = a().tm_hover == Some((kind, 0));
        let radius = if kind == H::TmAdd { 9.0 } else { 18.0 };
        let center = pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        if glass {
            glass_button_radius(r, dark, hover, radius);
            bar_button(r);
        } else {
            fill(r, neutro, radius);
            if hover {
                fill(r, if dark { rgb(255, 255, 255, 0.10) } else { rgb(0, 0, 0, 0.08) }, radius);
            }
        }
        if kind == H::TmAdd {
            icon_plus(center, txt, 7.0);
        } else {
            timer_icon(TimerIcon::Back, r, txt);
        }
        hit(kind, 0, r);
    }
}

fn timer_ring(center: Ponto, radius: f32, ratio: f32, track: Cor, progress: Cor) {
    const STROKE: f32 = 7.0;
    circle(center, radius, track, false, STROKE);
    if ratio <= 0.0 {
        return;
    }
    if ratio >= 0.9999 {
        circle(center, radius, progress, false, STROKE);
        return;
    }
    let angle = ratio * std::f32::consts::TAU;
    let first = pt(center.x, center.y - radius);
    let last = pt(center.x + radius * angle.sin(), center.y - radius * angle.cos());
    unsafe {
        let Ok(shape) = d2d().CreatePathGeometry() else { return };
        let Ok(sink) = shape.Open() else { return };
        sink.BeginFigure(first, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: last,
            size: D2D_SIZE_F { width: radius, height: radius },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if ratio > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        if sink.Close().is_err() {
            return;
        }
        br().SetColor(&progress);
        rt().DrawGeometry(&shape, br(), STROKE, None);
    }
    circle(first, STROKE / 2.0, progress, true, 0.0);
    circle(last, STROKE / 2.0, progress, true, 0.0);
}

fn timer_ring_time(utc_now: u64, now: u64, deadline: u64) -> Option<String> {
    // The countdown uses a monotonic clock. The displayed ring time uses local time.
    let offset_ms = i64::try_from(i128::from(deadline) - i128::from(now)).ok()?;
    let ticks = utc_now.checked_add_signed(offset_ms.checked_mul(10_000)?)?;
    let time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    let mut result = [0u16; 64];
    unsafe {
        FileTimeToSystemTime(&time, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTimeEx(None, &utc, &mut local).ok()?;
        (GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, Some(&local), PCWSTR::null(), Some(&mut result)) > 0).then(|| from_w(&result))
    }
}

fn timer_bell(c: Ponto, color: Cor) {
    fill(rf(c.x - 4.0, c.y - 5.0, c.x + 4.0, c.y + 3.0), color, 4.0);
    fill(rf(c.x - 5.5, c.y + 1.0, c.x + 5.5, c.y + 3.4), color, 1.2);
    circle(pt(c.x, c.y - 5.0), 1.1, color, true, 0.0);
    circle(pt(c.x, c.y + 4.1), 1.35, color, true, 0.0);
}

#[derive(Clone, Copy)]
enum TimerIcon {
    Play,
    Back,
    Pause,
    Close,
}

fn timer_icon(icon: TimerIcon, r: RectF, color: Cor) {
    let x = (r.left + r.right) / 2.0;
    let y = (r.top + r.bottom) / 2.0;
    let p = |dx: f32, dy: f32| pt(x + dx, y + dy);
    let strokes = match icon {
        TimerIcon::Play => [(p(-3.0, -6.0), p(4.0, 0.0)), (p(4.0, 0.0), p(-3.0, 6.0))],
        TimerIcon::Back => [(p(3.0, -6.0), p(-4.0, 0.0)), (p(-4.0, 0.0), p(3.0, 6.0))],
        TimerIcon::Pause => [(p(-3.0, -6.0), p(-3.0, 6.0)), (p(3.0, -6.0), p(3.0, 6.0))],
        TimerIcon::Close => [(p(-5.0, -5.0), p(5.0, 5.0)), (p(5.0, -5.0), p(-5.0, 5.0))],
    };
    unsafe {
        br().SetColor(&color);
        draw_strokes(rt(), br(), &strokes, 2.1, None);
    }
}

fn paint_timer_caret(h: HWND, value: &str, font: &IDWriteTextFormat, r: RectF, color: Cor) {
    if !value.is_ascii() || unsafe { GetFocus() } != h {
        return;
    }
    let selection = unsafe { SendMessageW(h, EM_GETSEL, WPARAM(0), LPARAM(0)) }.0 as usize;
    let (start, end) = (loword(selection) as usize, hiword(selection) as usize);
    let width = text_w(font, value);
    if start != end || start > value.len() || width + 4.0 > r.right - r.left {
        return;
    }
    let x = (r.left + r.right - width) / 2.0 + text_w(font, &value[..start]);
    let cy = (r.top + r.bottom) / 2.0;
    let half = (unsafe { font.GetFontSize() } * 0.36).min((r.bottom - r.top) / 2.0 - 4.0);
    fill(rf(x, cy - half, x + 1.0, cy + half), color, 0.0);
}

fn paint_timer(sz: D2D_SIZE_F, dark: bool, txt: Cor, gray: Cor, neutro: Cor) {
    let app = a();
    let formats = &app.tf;
    let tf = |i: usize| &formats[i];
    let hover = app.tm_hover;
    let accent = if dark { rgb(255, 179, 76, 1.0) } else { rgb(147, 66, 0, 1.0) };
    let tint = if dark { rgb(91, 60, 31, 1.0) } else { rgb(255, 226, 190, 1.0) };
    let green = if dark { rgb(32, 117, 66, 1.0) } else { rgb(20, 114, 61, 1.0) };
    let white = rgb(255, 255, 255, 1.0);
    let panel = if dark { rgb(38, 38, 40, 1.0) } else { rgb(246, 246, 248, 1.0) };
    let divider = if dark { rgb(67, 67, 71, 1.0) } else { rgb(210, 210, 217, 1.0) };
    let now = tick64();
    let ft_now = { let mut f = FILETIME::default(); unsafe { let _ = SystemTimeToFileTime(&comum::util::agora_utc(), &mut f); } f };
    let utc_now = u64::from(ft_now.dwHighDateTime) << 32 | u64::from(ft_now.dwLowDateTime);
    let cx = sz.width / 2.0;
    let control = |hits: &mut Vec<Hit>, r: RectF, label: &str, bg: Cor, fg: Cor, kind: H, arg: i32, enabled: bool| {
        let radius = if matches!(kind, H::TmStart | H::TmBack | H::TmCancel | H::TmToggle | H::TmRepeat) {
            (r.bottom - r.top) / 2.0
        } else {
            8.0
        };
        fill(r, bg, radius);
        if enabled {
            if hover == Some((kind, arg)) {
                let overlay = if dark || matches!(kind, H::TmStart | H::TmRepeat) {
                    rgb(255, 255, 255, 0.10)
                } else {
                    rgb(0, 0, 0, 0.09)
                };
                fill(r, overlay, radius);
            }
            hits.push(Hit { kind, arg, r });
        }
        text(label, tf(BTN), r, if enabled { fg } else { gray });
    };
    let icon_button = |hits: &mut Vec<Hit>, r: RectF, icon: TimerIcon, bg: Cor, fg: Cor, kind: H, arg: i32, enabled: bool| {
        control(hits, r, "", bg, fg, kind, arg, enabled);
        timer_icon(icon, r, if enabled { fg } else { gray });
    };
    let timer_command = |state| match state {
        TimerState::Finished => (TimerIcon::Play, green, white, H::TmRepeat),
        TimerState::Paused { .. } => (TimerIcon::Play, green, white, H::TmToggle),
        TimerState::Running { .. } => (TimerIcon::Pause, tint, accent, H::TmToggle),
    };
    let sound_picker = |hits: &mut Vec<Hit>, tone, id, top, width: f32| {
        let width = width.min(208.0);
        let (left, right) = (cx - width / 2.0, cx + width / 2.0);
        let sound_r = rf(left, top, right, top + 29.0);
        glass_field(sound_r, dark);
        control(hits, sound_r, "", col(0.0, 0.0, 0.0, 0.0), txt, H::TmSound, id, true);
        text(&tone_label(tone), tf(CARDSUBL), rf(left + 11.0, sound_r.top, right - 28.0, sound_r.bottom), txt);
        text("▾", tf(BTN), rf(right - 28.0, sound_r.top, right - 4.0, sound_r.bottom), txt);
    };
    let dial = |item: &Timer, center: Ponto, radius: f32| {
        let ms = item.remaining(now);
        let fraction = ms as f32 / (item.preset.seconds as f32 * 1000.0);
        let paused = matches!(item.state, TimerState::Paused { .. });
        timer_ring(center, radius, fraction, divider, if paused { gray } else { accent });
        let done = item.state == TimerState::Finished;
        let label = if done { tr_pick("Concluído", "Done") } else { fmt_time(ms + 999, false) };
        let font = if done { BTN } else if text_w(tf(TIMER_DIAL), &label) <= radius * 2.0 - 18.0 { TIMER_DIAL } else { TIMER_INPUT_SMALL };
        text(&label, tf(font), rf(center.x - radius + 8.0, center.y - 25.0, center.x + radius - 8.0, center.y + 25.0), txt);
        if let Some(time) = item.ring_deadline().and_then(|deadline| timer_ring_time(utc_now, now, deadline)) {
            let width = text_w(tf(CARDSUBL), &time);
            let left = center.x - (width + 16.0) / 2.0;
            let y = center.y - 33.0;
            let fg = if paused { gray } else { txt };
            timer_bell(pt(left + 5.5, y), fg);
            text(&time, tf(CARDSUBL), rf(left + 16.0, y - 9.0, left + 16.0 + width + 2.0, y + 9.0), fg);
        }
        let name = if item.preset.name.is_empty() { tr("Timer") } else { item.preset.name.clone() };
        let name_half = radius * 0.72;
        let name_r = rf(center.x - name_half, center.y + 19.0, center.x + name_half, center.y + 48.0);
        text(&name, tf(TIMER_NAME), name_r, if item.preset.name.is_empty() { gray } else { txt });
        name_r
    };

    if app.tm_view == TimerView::Compose {
        let width = (sz.width - 36.0).clamp(136.0, 414.0);
        let left = cx - width / 2.0;
        let top = app.tb + ((sz.height - app.tb - 287.0) / 2.0).max(10.0);
        let cell = (width - 40.0) / 3.0;
        let font = [TIMER_INPUT, TIMER_INPUT_MEDIUM, TIMER_DIAL].into_iter()
            .find(|&font| text_w(tf(font), "88") + 6.0 <= cell)
            .unwrap_or(TIMER_INPUT_SMALL);
        let digit_font = tf(font);
        let digit_size = unsafe { digit_font.GetFontSize() };
        let highlight_w = (text_w(digit_font, "88") + 4.0).min(cell);
        let highlight_h = (digit_size * 0.81).min(86.0);
        let error = if dark { rgb(255, 128, 122, 1.0) } else { rgb(165, 34, 28, 1.0) };
        let orange = if dark { rgb(183, 89, 30, 1.0) } else { rgb(168, 73, 19, 1.0) };
        for (i, (unit, name)) in Unit::ALL.into_iter().zip(["hr", "min", "sec"]).enumerate() {
            let x = left + i as f32 * (cell + 20.0);
            let r = rf(x, top + 26.0, x + cell, top + 112.0);
            let invalid = app.tm_invalid == Some(unit);
            let editing = app.tm_editing == Some(unit);
            let active = hover == Some((H::TmEdit, unit as i32));
            let label = if invalid { format!("! {name}") } else { name.into() };
            text(&label, tf(CARDSUB), rf(r.left, top, r.right, r.top), if invalid { error } else { gray });
            if editing {
                let field = app2d::s().field.h;
                let value = timer_field_value(field);
                let mx = (r.left + r.right) / 2.0;
                let my = (r.top + r.bottom) / 2.0;
                fill(rf(mx - highlight_w / 2.0, my - highlight_h / 2.0, mx + highlight_w / 2.0, my + highlight_h / 2.0), orange, 3.5);
                text(&value, digit_font, r, white);
                paint_timer_caret(field, &value, digit_font, r, white);
            } else {
                text(&format!("{:02}", unit.value(app.tm_preset.seconds)), digit_font, r, txt);
                if invalid || active {
                    fill(rf(r.left + 8.0, r.bottom, r.right - 8.0, r.bottom + 2.0), if invalid { error } else { accent }, 0.0);
                }
            }
            app.hits.push(Hit { kind: H::TmEdit, arg: unit as i32, r });
            if i + 1 < Unit::ALL.len() {
                let cy = (r.top + r.bottom) / 2.0;
                let gap = digit_size * 0.14;
                for y in [cy - gap, cy + gap] {
                    circle(pt(r.right + 10.0, y), digit_size * 0.031, gray, true, 0.0);
                }
            }
        }
        let name_width = width.min(208.0);
        let (left, right) = (cx - name_width / 2.0, cx + name_width / 2.0);
        let name_r = rf(left, top + 133.0, right, top + 159.0);
        let (name, fg) = if app.tm_preset.name.is_empty() { (tr("Timer"), gray) } else { (app.tm_preset.name.clone(), txt) };
        control(&mut app.hits, name_r, "", col(0.0, 0.0, 0.0, 0.0), fg, H::TmName, 0, true);
        text(&name, tf(CARDSUBL), rf(left + 11.0, name_r.top, right - 11.0, name_r.bottom), fg);
        sound_picker(&mut app.hits, app.tm_preset.tone, 0, top + 166.0, width);
        let can_start = app.tm_invalid.is_none() && app.tm_preset.seconds != 0;
        let can_cancel = !app.timers.is_empty();
        let button_w = (width / 2.0 - 8.0).min(142.0);
        let by = (app.tb + (sz.height - app.tb) * 0.80).max(top + 214.0);
        control(&mut app.hits, rf(cx - 8.0 - button_w, by, cx - 8.0, by + 30.0), &tr("Cancelar"), if can_cancel { neutro } else { panel }, txt, H::TmBack, 1, can_cancel);
        control(&mut app.hits, rf(cx + 8.0, by, cx + 8.0 + button_w, by + 30.0), &tr("Iniciar"), if can_start { green } else { neutro }, white, H::TmStart, 0, can_start);
        return;
    }

    if let TimerView::Detail(id) = app.tm_view {
        if let Some(item) = app.timers.iter().find(|item| item.id == id) {
            let width = (sz.width - 44.0).clamp(150.0, 492.0);
            let top = app.tb + ((sz.height - app.tb - 282.0) / 2.0).max(14.0);
            let center = pt(cx, top + 88.0);
            let name_r = dial(item, center, 77.0);
            app.hits.push(Hit { kind: H::TmName, arg: id, r: name_r });
            let sound_y = top + 183.0;
            sound_picker(&mut app.hits, item.preset.tone, id, sound_y, width);
            let by = sound_y + 50.0;
            icon_button(&mut app.hits, rf(cx - 68.0, by, cx - 4.0, by + 38.0), TimerIcon::Close, neutro, txt, H::TmCancel, id, true);
            let (icon, bg, fg, action) = timer_command(item.state);
            icon_button(&mut app.hits, rf(cx + 4.0, by, cx + 68.0, by + 38.0), icon, bg, fg, action, id, true);
            return;
        }
    }

    const GAP: f32 = 14.0;
    const CARD_HEIGHT: f32 = 220.0;
    let width = (sz.width - 44.0).max(128.0).min(992.0);
    let left = cx - width / 2.0;
    let right = left + width;
    let list_top = app.tb + 18.0;
    let list_end = sz.height - 12.0;
    let list_height = (list_end - list_top).max(0.0);
    let columns = (((width + GAP) / (206.0 + GAP)).floor() as usize).clamp(1, 4);
    let card_width = ((width + GAP) / columns as f32 - GAP).min(268.0);
    let rows = app.timers.len().div_ceil(columns);
    let cards_height = (rows as f32 * (CARD_HEIGHT + GAP) - GAP).max(0.0);
    app.tm_scroll_max = (cards_height - list_height).max(0.0);
    app.tm_scroll = app.tm_scroll.min(app.tm_scroll_max);
    if list_height == 0.0 {
        return;
    }

    let first_hit = app.hits.len();
    let scrolled_top = list_top - app.tm_scroll;
    push_clip(rf(left, list_top, right, list_end));
    for (i, item) in app.timers.iter().enumerate() {
        let y = scrolled_top + (i / columns) as f32 * (CARD_HEIGHT + GAP);
        if y + CARD_HEIGHT <= list_top || y >= list_end {
            continue;
        }
        let x = left + (i % columns) as f32 * (card_width + GAP);
        let center = pt(x + card_width / 2.0, y + 104.0);
        let radius = (card_width / 2.0 - 12.0).min(65.0);
        let card = rf(x, y, x + card_width, y + CARD_HEIGHT);
        fill(card, panel, 14.0);
        if hover == Some((H::TmFocus, item.id)) {
            circle(center, radius - 5.0, neutro, true, 0.0);
        }
        dial(item, center, radius);
        let focus = rf(x + 10.0, y + 5.0, card.right - 10.0, y + 170.0);
        app.hits.push(Hit { kind: H::TmFocus, arg: item.id, r: focus });
        let by = y + 178.0;
        icon_button(&mut app.hits, rf(x + 10.0, by, x + 42.0, by + 32.0), TimerIcon::Close, neutro, txt, H::TmCancel, item.id, true);
        let (icon, bg, fg, action) = timer_command(item.state);
        icon_button(&mut app.hits, rf(card.right - 42.0, by, card.right - 10.0, by + 32.0), icon, bg, fg, action, item.id, true);
    }
    pop_clip();
    for item in &mut app.hits[first_hit..] {
        item.r.top = item.r.top.max(list_top);
        item.r.bottom = item.r.bottom.min(list_end);
    }
    if app.tm_scroll_max > 0.0 {
        let size = (list_height * list_height / cards_height).max(12.0).min(list_height);
        let pos = list_top + (list_height - size) * app.tm_scroll / app.tm_scroll_max;
        fill(rf(right + 5.0, pos, right + 8.0, pos + size), gray, 1.5);
    }
}

fn paint() {
    if !begin_paint() {
        return;
    }
    a().hits.clear();
    let dark = dark();
    let sz = size();
    let txt = if dark { rgb(245, 245, 247, 1.0) } else { rgb(29, 29, 31, 1.0) };
    let gray = if dark { rgb(152, 152, 157, 1.0) } else { rgb(134, 134, 139, 1.0) };
    let linha = if dark { rgb(255, 255, 255, 0.10) } else { rgb(0, 0, 0, 0.10) };
    let neutro = if dark { rgb(58, 58, 60, 1.0) } else { rgb(229, 229, 234, 1.0) };
    clear(if dark { rgb(30, 30, 30, 1.0) } else { rgb(255, 255, 255, 1.0) });
    let gg = bar() > 0.0;
    let tb = a().tb;
    if gg {
        paint_tabs_golden(sz, dark);
    } else {
        let seg_w = if a().tab == 3 { ((sz.width - 116.0) / 4.0).clamp(38.0, 120.0) } else { 120.0 };
        let sx = sz.width / 2.0 - seg_w * 2.0;
        fill(rf(sx, 14.0, sx + seg_w * 4.0, 40.0), if dark { rgb(58, 58, 60, 1.0) } else { rgb(232, 232, 237, 1.0) }, 7.0);
        for i in 0..4 {
            let r = rf(sx + i as f32 * seg_w + 2.0, 16.0, sx + (i + 1) as f32 * seg_w - 2.0, 38.0);
            if a().tab == i {
                fill(r, if dark { rgb(99, 99, 102, 1.0) } else { rgb(255, 255, 255, 1.0) }, 6.0);
            }
            text(&tr(TABS[i as usize]), tf(SEG), r, txt);
            hit(H::Tab, i, r);
        }
        if a().tab <= 1 {
            let add = rf(sz.width - 46.0, 12.0, sz.width - 14.0, 42.0);
            text("\u{E710}", tf(ICON), add, txt);
            hit(H::Add, 0, add);
        }
    }
    if a().tab == 3 {
        paint_timer_toolbar(sz, dark, gg, txt, neutro);
    }
    fill(rf(0.0, tb - 1.0, sz.width, tb), linha, 0.0);
    let (x, w_) = (28.0, sz.width - 28.0);
    match a().tab {
        0 if gg => paint_world_golden(sz, dark),
        0 => {
            let here = local_now();
            let mut y = tb + 8.0;
            for (k, &i) in a().world.clone().iter().enumerate() {
                let Some(t) = city_time(i) else { continue };
                let (day, off) = diff_texto(&t, &here);
                let row = rf(x, y, w_, y + 74.0);
                text(&(day + &off), tf(SUB), rf(x, y + 10.0, w_ - 200.0, y + 30.0), gray);
                text(&city_name(i), tf(ROW), rf(x, y + 30.0, w_ - 200.0, y + 60.0), txt);
                text(&format!("{}:{:02}", t.wHour, t.wMinute), tf(BIGR), rf(w_ - 220.0, y, w_, y + 74.0), txt);
                fill(rf(x, y + 74.0, w_, y + 75.0), linha, 0.0);
                hit(H::World, k as i32, row);
                y += 75.0;
            }
        }
        1 => {
            let mut y = tb + 8.0;
            if a().alarms.is_empty() {
                text(&tr("Nenhum Alarme"), tf(ROW), rf(0.0, tb, sz.width, sz.height * 0.6), gray);
            }
            for (k, al) in a().alarms.clone().iter().enumerate() {
                let k = k as i32;
                let trr = rf(x, y, x + 220.0, y + 60.0);
                text(&format!("{}:{:02}", al.hh, al.mm), tf(BIG), trr, if al.on { txt } else { gray });
                let mut sub = if al.label.is_empty() { tr("Alarme") } else { al.label.clone() };
                match al.days {
                    0x7F => sub += &format!(", {}", tr("todos os dias")),
                    0x3E => sub += &format!(", {}", tr("dias de semana")),
                    0x41 => sub += &format!(", {}", tr("fins de semana")),
                    _ => {}
                }
                text(&sub, tf(SUB), rf(x, y + 56.0, w_ - 100.0, y + 76.0), gray);
                hit(H::AlarmTime, k, trr);
                let sw = rf(w_ - 60.0, y + 26.0, w_ - 10.0, y + 54.0);
                fill(sw, if al.on { rgb(48, 209, 88, 1.0) } else if dark { rgb(72, 72, 74, 1.0) } else { rgb(229, 229, 234, 1.0) }, 14.0);
                circle(pt(if al.on { sw.right - 14.0 } else { sw.left + 14.0 }, (sw.top + sw.bottom) / 2.0), 12.0, rgb(255, 255, 255, 1.0), true, 1.5);
                hit(H::Switch, k, sw);
                hit(H::Alarm, k, rf(x, y, w_ - 70.0, y + 84.0));
                fill(rf(x, y + 84.0, w_, y + 85.0), linha, 0.0);
                y += 86.0;
            }
        }
        2 => {
            let now = sw_now();
            text(&fmt_time(now, true), tf(HUGE), rf(0.0, tb + 20.0, sz.width, tb + 150.0), txt);
            let (by, cx) = (tb + 170.0, sz.width / 2.0);
            let running = a().sw_run;
            button(rf(cx - 190.0, by, cx - 30.0, by + 44.0), &if running { tr("Volta") } else { tr("Zerar") }, neutro, txt, H::SwA, 0);
            let (cb, cf_) = if running { (rgb(255, 69, 58, 0.25), rgb(255, 69, 58, 1.0)) } else { (rgb(48, 209, 88, 0.25), rgb(48, 209, 88, 1.0)) };
            button(rf(cx + 30.0, by, cx + 190.0, by + 44.0), &if running { tr("Parar") } else { tr("Iniciar") }, cb, cf_, H::SwB, 0);
            let g_laps = a().laps.clone();
            let mut laps = g_laps.clone();
            let done: u64 = g_laps.iter().sum();
            if now > 0 || !laps.is_empty() {
                laps.push(now - done);
            }
            let (mut best, mut worst) = (-1i32, -1i32);
            if g_laps.len() >= 2 {
                for i in 0..g_laps.len() as i32 {
                    if best < 0 || g_laps[i as usize] < g_laps[best as usize] {
                        best = i;
                    }
                    if worst < 0 || g_laps[i as usize] > g_laps[worst as usize] {
                        worst = i;
                    }
                }
            }
            let mut y = by + 70.0;
            let mut i = laps.len() as i32 - 1;
            while i >= 0 && y < sz.height - 20.0 {
                let c = if i == best {
                    rgb(48, 209, 88, 1.0)
                } else if i == worst {
                    rgb(255, 69, 58, 1.0)
                } else {
                    txt
                };
                text(&cf!(tr("Volta %d"), i + 1), tf(ROW), rf(x + 60.0, y, w_, y + 34.0), c);
                text(&fmt_time(laps[i as usize], true), tf(MONO), rf(x, y, w_ - 60.0, y + 34.0), c);
                fill(rf(x + 60.0, y + 34.0, w_ - 60.0, y + 35.0), linha, 0.0);
                y += 35.0;
                i -= 1;
            }
        }
        _ => paint_timer(sz, dark, txt, gray, neutro),
    }
    end_paint();
}

fn play_timer_tone(tone: Tone) {
    let alias = match tone {
        Tone::Default => w!("SystemExclamation"),
        Tone::Chime => w!("SystemNotification"),
        Tone::Silent => return,
        Tone::Installed(name) => {
            let path = timer_sound_dir().join(format!("{name}.wav"));
            let path = wz(&path.to_string_lossy());
            if unsafe { PlaySoundW(pc(&path), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT) }.as_bool() {
                return;
            }
            w!("SystemExclamation")
        }
    };
    unsafe { let _ = PlaySoundW(alias, None, SND_ALIAS | SND_ASYNC); }
}

fn flash_window() {
    unsafe {
        let fw = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd: wnd(), dwFlags: FLASHW_ALL | FLASHW_TIMERNOFG, uCount: 6, dwTimeout: 0 };
        let _ = FlashWindowEx(&fw);
    }
}

fn check_alarms() {
    let t = local_now();
    let now = t.wHour as i32 * 60 + t.wMinute as i32;
    if now == a().last_alarm_min {
        return;
    }
    let first = a().last_alarm_min < 0;
    a().last_alarm_min = now;
    if first {
        return;
    }
    if find_window("ShellMensagens").is_some() {
        return; // o Shell toca
    }
    let mut changed = false;
    for k in 0..a().alarms.len() {
        let al = a().alarms[k].clone();
        if !al.on || al.hh != t.wHour as i32 || al.mm != t.wMinute as i32 {
            continue;
        }
        if al.days != 0 && al.days & (1 << t.wDayOfWeek) == 0 {
            continue;
        }
        if al.days == 0 {
            a().alarms[k].on = false;
            changed = true;
        }
        flash_window();
        play_timer_tone(Tone::Default);
        if changed {
            save();
        }
        let msg = format!("{}\n{}:{:02}", if al.label.is_empty() { tr("Alarme") } else { al.label.clone() }, al.hh, al.mm);
        message_box(&msg, &tr("Relógio"), MB_OK | MB_ICONINFORMATION | MB_TOPMOST);
    }
    if changed {
        save();
        invalidate();
    }
}

fn tick() {
    check_alarms();
    let now = tick64();
    let app = a();
    let mut finished = false;
    let mut tone = Tone::Silent;
    let mut running = false;
    for item in &mut app.timers {
        if item.finish_if_due(now) {
            finished = true;
            if tone == Tone::Silent {
                tone = item.preset.tone;
            }
        }
        running |= matches!(item.state, TimerState::Running { .. });
    }
    app.tick_n += 1;
    // o Shell desliga no arquivo o alarme de uma vez só que tocou: sem reler, a próxima gravação daqui o ligava de novo
    if app.tick_n % 20 == 0 && !app2d::modo_foto() && app.lido_em != Some(data_do_arquivo()) {
        load();
        invalidate();
    }
    let repaint = (app.tab == 2 && app.sw_run) || (app.tab == 3 && running) || app.tick_n % 20 == 0;
    if finished {
        unsafe {
            if !app2d::modo_foto() && !IsWindowVisible(wnd()).as_bool() {
                app.tab = 3;
                let _ = ShowWindow(wnd(), SW_SHOWNOACTIVATE); // a janela fechada volta para mostrar qual timer acabou
            }
        }
        flash_window();
        play_timer_tone(tone);
    }
    if finished || repaint {
        invalidate();
    }
}

/// Fuso IANA -> nome do fuso do Windows, pelo ICU do Windows (icu.dll)
fn windows_tz(iana: &str) -> String {
    unsafe {
        let Ok(icu) = LoadLibraryExW(w!("icu.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return String::new() };
        let Some(f) = GetProcAddress(icu, s!("ucal_getWindowsTimeZoneID")) else { return String::new() };
        let f: unsafe extern "C" fn(*const u16, i32, *mut u16, i32, *mut i32) -> i32 = std::mem::transmute(f);
        let w_ = w(iana);
        let mut out = [0u16; 128];
        let mut st = 0i32;
        let n = f(w_.as_ptr(), w_.len() as i32, out.as_mut_ptr(), 127, &mut st);
        if st > 0 || n <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&out[..n as usize])
        }
    }
}

fn find_city(q: String) {
    if q.is_empty() {
        return;
    }
    let h = wnd().0 as usize;
    std::thread::spawn(move || {
        let path = format!("/v1/search?count=1&language={}&name={}", idioma::code(), rede::url_encode(&q));
        let body = rede::get("geocoding-api.open-meteo.com", &path, "WacOS-Clock/1.0", 64 * 1024).unwrap_or_default();
        let body = String::from_utf8_lossy(&body).into_owned();
        let c = if body.contains("\"results\"") {
            Custom { name: rede::json_field(&body, "name"), tz: rede::json_field(&body, "timezone") }
        } else {
            Custom { name: String::new(), tz: String::new() }
        };
        let p = Box::into_raw(Box::new(c));
        unsafe {
            if PostMessageW(HWND(h as *mut _), WM_CITYFOUND, WPARAM(0), LPARAM(p as isize)).is_err() {
                drop(Box::from_raw(p));
            }
        }
    });
}
fn city_found(c: Box<Custom>) {
    let tz = if c.tz.is_empty() { String::new() } else { windows_tz(&c.tz) };
    if c.name.is_empty() || tz.is_empty() {
        message_box(&tr("Cidade não encontrada."), &tr("Relógio"), MB_OK | MB_ICONINFORMATION);
    } else {
        let a = a();
        let idx = match a.custom.iter().position(|x| x.name == c.name && x.tz == tz) {
            Some(i) => i,
            None => {
                a.custom.push(Custom { name: c.name.clone(), tz });
                a.custom.len() - 1
            }
        };
        let id = CUSTOM0 + idx as i32;
        if !a.world.contains(&id) {
            a.world.push(id);
        }
        save();
        grava_widget();
    }
    invalidate();
}
fn add_city(scr: POINT) {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        append_menu(m, MF_STRING, 9999, &tr("Outra Cidade…"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        for (i, c) in CITIES.iter().enumerate() {
            append_menu(m, MF_STRING | if a().world.contains(&(i as i32)) { MF_CHECKED } else { MF_UNCHECKED }, i + 1, &tr(c.0));
        }
        let c = TrackPopupMenu(m, TPM_RETURNCMD, scr.x, scr.y, 0, wnd(), None).0;
        let _ = DestroyMenu(m);
        if c == 9999 {
            let sz = size();
            let tb = a().tb;
            field_open(rf(sz.width - 300.0, tb + 12.0, sz.width - 24.0, tb + 36.0), "", 14.0, false, |t, key| {
                if key == VK_RETURN.0 as i32 {
                    find_city(t);
                }
            });
            return;
        }
        if c > 0 && (c as usize) <= CITIES.len() && !a().world.contains(&(c - 1)) {
            a().world.push(c - 1);
            save();
            grava_widget();
        }
    }
}
/// "7:30", "0730", "19h30", "7 pm": the time in 24 hours
fn parse_time(s: &str) -> Option<(i32, i32)> {
    let s = s.trim().to_lowercase();
    let parts: Vec<&str> = s.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).collect();
    let (mut hh, mm): (i32, i32) = match parts[..] {
        [d] if d.len() <= 2 => (d.parse().ok()?, 0),
        [d] => (d[..d.len() - 2].parse().ok()?, d[d.len() - 2..].parse().ok()?),
        [h, m, ..] => (h.parse().ok()?, m.parse().ok()?), // "7:30:00": the seconds don't matter
        [] => return None,
    };
    // the half of the day used to be ignored: "7:30 pm" set the alarm for 7:30 in the morning
    // "p. m." (with a space or a no-break space when the time is pasted) counts too
    let marker: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let has = |marks: &[&str]| marks.iter().any(|m| marker.contains(m));
    let (am, pm) = (has(&["am", "a.m", "上午", "午前", "오전"]), has(&["pm", "p.m", "下午", "午後", "오후"]));
    if pm && (1..12).contains(&hh) {
        hh += 12;
    } else if am && hh == 12 {
        hh = 0;
    } else if (am && hh > 12) || (pm && hh == 0) {
        return None; // "15:00 am", "0:30 pm"
    }
    ((0..24).contains(&hh) && (0..60).contains(&mm)).then_some((hh, mm))
}
#[cfg(test)]
mod alarm_time_tests {
    use super::parse_time;

    #[test]
    fn the_half_of_the_day_counts() {
        for (text, time) in [("7:30 pm", (19, 30)), ("7:30PM", (19, 30)), ("7 p.m.", (19, 0)), ("730pm", (19, 30)), ("7:30 am", (7, 30)), ("12 am", (0, 0)), ("12:15 pm", (12, 15)), ("下午7:30", (19, 30)), ("19:30 pm", (19, 30))] {
            assert_eq!(parse_time(text), Some(time), "{text}");
        }
        for text in ["15:00 am", "0:30 pm", "13:75 pm"] {
            assert_eq!(parse_time(text), None, "{text}");
        }
    }

    #[test]
    fn times_in_24_hours_read_as_before() {
        for (text, time) in [("7", (7, 0)), ("19", (19, 0)), ("730", (7, 30)), ("0730", (7, 30)), ("7:30", (7, 30)), ("19h30", (19, 30)), ("7:05", (7, 5)), ("7:5", (7, 5)), ("7:30:00", (7, 30))] {
            assert_eq!(parse_time(text), Some(time), "{text}");
        }
        for text in ["", "abc", "24:00", "7:60", "99999999999"] {
            assert_eq!(parse_time(text), None, "{text}");
        }
    }
}
fn edit_alarm_time(k: i32) {
    let Some(h) = a().hits.iter().find(|h| h.kind == H::AlarmTime && h.arg == k).copied() else { return };
    let al = a().alarms[k as usize].clone();
    let id = al.id;
    field_open(rf(h.r.left, h.r.top + 10.0, h.r.left + 160.0, h.r.bottom - 10.0), &format!("{}:{:02}", al.hh, al.mm), 30.0, false, move |t, key| {
        if key == VK_ESCAPE.0 as i32 {
            return;
        }
        if let Some((hh, mm)) = parse_time(&t) {
            for x in a().alarms.iter_mut().filter(|x| x.id == id) {
                x.hh = hh;
                x.mm = mm;
                x.on = true;
            }
            save();
        }
    });
}
fn add_alarm() {
    let t = local_now();
    let id = a().next_id;
    a().next_id += 1;
    a().alarms.push(Alarm { id, hh: (t.wHour as i32 + 1) % 24, mm: 0, on: true, label: String::new(), days: 0 });
    save();
    paint();
    edit_alarm_time(a().alarms.len() as i32 - 1);
}
fn alarm_menu(k: i32, scr: POINT) {
    unsafe {
        let (Ok(m), Ok(rep)) = (CreatePopupMenu(), CreatePopupMenu()) else { return };
        let d = a().alarms[k as usize].days;
        let ck = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
        append_menu(rep, MF_STRING | ck(d == 0), 10, &tr("Nunca"));
        append_menu(rep, MF_STRING | ck(d == 0x7F), 11, &tr("Todos os Dias"));
        append_menu(rep, MF_STRING | ck(d == 0x3E), 12, &tr("Dias de Semana"));
        append_menu(rep, MF_STRING | ck(d == 0x41), 13, &tr("Fins de Semana"));
        append_menu(m, MF_STRING, 1, &tr("Editar Hora"));
        append_menu(m, MF_STRING, 2, &tr("Renomear"));
        append_menu(m, MF_POPUP, rep.0 as usize, &tr("Repetir"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        append_menu(m, MF_STRING, 3, &tr("Apagar"));
        let c = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, scr.x, scr.y, 0, wnd(), None).0;
        let _ = DestroyMenu(m);
        match c {
            1 => edit_alarm_time(k),
            2 => {
                if let Some(h) = a().hits.iter().find(|h| h.kind == H::Alarm && h.arg == k).copied() {
                    let al = a().alarms[k as usize].clone();
                    let id = al.id;
                    field_open(rf(h.r.left, h.r.top + 56.0, h.r.right, h.r.top + 76.0), &al.label, 13.0, false, move |t, key| {
                        if key == VK_ESCAPE.0 as i32 {
                            return;
                        }
                        for x in a().alarms.iter_mut().filter(|x| x.id == id) {
                            x.label = t.clone();
                        }
                        save();
                    });
                }
            }
            3 => {
                a().alarms.remove(k as usize);
                save();
            }
            10..=13 => {
                a().alarms[k as usize].days = [0, 0x7F, 0x3E, 0x41][(c - 10) as usize];
                save();
            }
            _ => {}
        }
        invalidate();
    }
}
fn sw_toggle() {
    let a = a();
    if a.sw_run {
        a.sw_acc = sw_now();
        a.sw_run = false;
    } else {
        a.sw_start = tick64();
        a.sw_run = true;
    }
}

/// outra instância pedindo uma aba (a Central de Controle abre o Relógio na aba do controle, issue #99)
static MSG_ABA: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let ma = MSG_ABA.load(std::sync::atomic::Ordering::Relaxed);
        if ma != 0 && m == ma {
            if w_.0 <= 3 {
                if a().tab == 3 && w_.0 != 3 {
                    field_close();
                }
                a().tab = w_.0 as i32;
                a().tm_hover = None;
                timer_pedido(l.0 as u32);
                let _ = comum::windows::Win32::Graphics::Gdi::InvalidateRect(h, None, false);
            }
            return LRESULT(0);
        }
        match m {
            WM_PAINT => return wm_paint(h, paint),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                if a().tab == 3 {
                    field_close();
                }
                on_size(l);
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                if a().tab == 3 {
                    field_close();
                }
                on_dpi(w_, l);
                return LRESULT(0);
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                let enabled = BOOL::from(dark());
                let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, (&enabled as *const BOOL).cast(), std::mem::size_of::<BOOL>() as u32);
                invalidate();
                return LRESULT(0);
            }
            WM_TIMECHANGE => {
                a().tz_cache.clear();
                a().tz_missing.clear();
                invalidate();
                return LRESULT(0);
            }
            WM_CTLCOLOREDIT => return field_colors(comum::windows::Win32::Graphics::Gdi::HDC(w_.0 as *mut _), if dark() { colorref(30, 30, 30) } else { colorref(255, 255, 255) }),
            WM_FIELDLOST => {
                let fh = app2d::s().field.h;
                if !fh.0.is_null() && GetFocus() != fh {
                    field_close();
                }
                return LRESULT(0);
            }
            WM_COMMAND if a().tm_editing.is_some() && hiword(w_.0) == EN_CHANGE && HWND(l.0 as *mut _) == app2d::s().field.h => {
                invalidate();
                return LRESULT(0);
            }
            WM_CLOSE if a().timers.iter().any(|t| matches!(t.state, TimerState::Running { .. })) => {
                // como no Mac, o timer continua com o Relógio fechado. A marca diz ao Shell para não encerrar o processo
                field_close();
                let _ = SetPropW(h, w!("WacOSSegundoPlano"), HANDLE(1 as *mut _));
                let _ = ShowWindow(h, SW_HIDE);
                return LRESULT(0);
            }
            WM_TIMER => {
                if IsWindowVisible(h).as_bool() {
                    let _ = RemovePropW(h, w!("WacOSSegundoPlano")); // voltou: encerrar volta a valer
                }
                tick();
                return LRESULT(0);
            }
            WM_CITYFOUND => {
                city_found(Box::from_raw(l.0 as *mut Custom));
                return LRESULT(0);
            }
            WM_MOUSEMOVE if a().tab == 3 => {
                let (x, y) = (get_x_lparam(l) as f32 / sc(), get_y_lparam(l) as f32 / sc());
                let hovered = a().hits.iter().find(|ht| ht.kind.timer() && in_rect(&ht.r, x, y)).map(|ht| (ht.kind, ht.arg));
                if hovered != a().tm_hover {
                    a().tm_hover = hovered;
                    invalidate();
                }
                let mut tracking = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut tracking);
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                if a().tm_hover.take().is_some() {
                    invalidate();
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL if a().tab == 3 && a().tm_view == TimerView::All => {
                field_close();
                let delta = hiword(w_.0) as i16 as f32;
                let app = a();
                comum::liquido::rolar_campo(&mut app.tm_scroll, -delta * (78.0 / 120.0), app.tm_scroll_max, h); // rolagem com mola e elástico (Animações líquidas)
                app.tm_hover = None;
                invalidate();
                return LRESULT(0);
            }
            WM_LBUTTONDOWN | WM_RBUTTONUP => {
                let s_ = sc();
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                if m == WM_LBUTTONDOWN {
                    if let Some(unit) = a().tm_editing {
                        if a().hits.iter().any(|ht| ht.kind == H::TmEdit && ht.arg == unit as i32 && in_rect(&ht.r, x, y)) {
                            SendMessageW(app2d::s().field.h, EM_SETSEL, WPARAM(0), LPARAM(-1));
                            invalidate();
                            return LRESULT(0);
                        }
                    }
                }
                if !app2d::s().field.h.0.is_null() {
                    field_close();
                }
                let scr = to_screen(h, get_x_lparam(l), get_y_lparam(l));
                let right = m == WM_RBUTTONUP;
                for ht in a().hits.clone() {
                    if !in_rect(&ht.r, x, y) {
                        continue;
                    }
                    if ht.kind.timer() && (right || a().tab != 3) {
                        return LRESULT(0);
                    }
                    let a = a();
                    match ht.kind {
                        H::Tab => {
                            a.tab = ht.arg;
                            a.tm_hover = None;
                        }
                        H::Add => {
                            if a.tab == 0 {
                                add_city(scr)
                            } else {
                                add_alarm()
                            }
                        }
                        H::World => {
                            if right {
                                if let Ok(mm) = CreatePopupMenu() {
                                    append_menu(mm, MF_STRING, 1, &tr("Apagar"));
                                    if TrackPopupMenu(mm, TPM_RETURNCMD | TPM_RIGHTBUTTON, scr.x, scr.y, 0, h, None).0 == 1 {
                                        a.world.remove(ht.arg as usize);
                                        save();
                                        grava_widget();
                                    }
                                    let _ = DestroyMenu(mm);
                                }
                            }
                        }
                        H::Switch => {
                            let al = &mut a.alarms[ht.arg as usize];
                            al.on = !al.on;
                            save();
                        }
                        H::AlarmTime => {
                            if right {
                                alarm_menu(ht.arg, scr)
                            } else {
                                edit_alarm_time(ht.arg)
                            }
                        }
                        H::Alarm => {
                            if right {
                                alarm_menu(ht.arg, scr)
                            } else {
                                continue;
                            }
                        }
                        H::SwA => {
                            if a.sw_run {
                                let done: u64 = a.laps.iter().sum();
                                let n = sw_now();
                                a.laps.push(n - done);
                            } else {
                                a.sw_acc = 0;
                                a.laps.clear();
                            }
                        }
                        H::SwB => sw_toggle(),
                        H::TmAdd => {
                            if a.tm_view == TimerView::Compose {
                                timer_quick_menu(ht.r);
                            } else {
                                a.tm_invalid = None;
                                a.tm_preset = Preset::default();
                                show_timer(TimerView::Compose);
                            }
                        }
                        H::TmBack => show_timer(TimerView::All),
                        H::TmEdit => {
                            if let Some(&unit) = Unit::ALL.get(ht.arg as usize) {
                                edit_duration(unit);
                            }
                        }
                        H::TmName => edit_timer_name(ht.arg, ht.r),
                        H::TmSound => timer_sound_menu(ht.arg, ht.r),
                        H::TmStart => {
                            if a.tm_view == TimerView::Compose && a.tm_invalid.is_none() && a.tm_preset.seconds != 0 {
                                start_timer(a.tm_preset.clone());
                            }
                        }
                        H::TmToggle => {
                            if let Some(item) = a.timers.iter_mut().find(|item| item.id == ht.arg) {
                                item.toggle(tick64());
                            }
                        }
                        H::TmCancel => {
                            a.timers.retain(|item| item.id != ht.arg);
                            if a.timers.is_empty() {
                                show_timer(TimerView::Compose);
                            } else if a.tm_view == TimerView::Detail(ht.arg) {
                                show_timer(TimerView::All);
                            }
                        }
                        H::TmRepeat => {
                            if let Some(i) = a.timers.iter().position(|item| item.id == ht.arg && item.state == TimerState::Finished) {
                                let item = a.timers.remove(i);
                                start_timer(item.preset);
                            }
                        }
                        H::TmFocus => show_timer(TimerView::Detail(ht.arg)),
                    }
                    invalidate();
                    return LRESULT(0);
                }
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                let ctrl = key_down(VK_CONTROL.0);
                let k = w_.0 as u32;
                if ctrl && ('1' as u32..='4' as u32).contains(&k) {
                    a().tab = (k - '1' as u32) as i32;
                    a().tm_hover = None;
                    invalidate();
                } else if ctrl && k == 'W' as u32 {
                    let _ = DestroyWindow(h);
                } else if k == VK_SPACE.0 as u32 && a().tab == 2 {
                    sw_toggle();
                    invalidate();
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w_, l)
    }
}

fn update_clock_formats() {
    let disp = if comum::tema::atual() != comum::tema::Tema::Leopard && has_font("SF Pro Display") { "SF Pro Display".to_string() } else { family() };
    let ic = icon_family();
    use DWRITE_TEXT_ALIGNMENT_CENTER as C;
    use DWRITE_TEXT_ALIGNMENT_LEADING as L;
    use DWRITE_TEXT_ALIGNMENT_TRAILING as T;
    let f = |s: f32, w_: DWRITE_FONT_WEIGHT, al: DWRITE_TEXT_ALIGNMENT, fam: Option<&str>| fmt_full(s, w_, al, false, fam);
    let timer_name = fmt_full(12.0, DWRITE_FONT_WEIGHT_NORMAL, C, true, None);
    unsafe {
        let _ = timer_name.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let _ = timer_name.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 14.0, 11.0);
        let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
        let ellipsis = dw().CreateEllipsisTrimmingSign(&timer_name).ok();
        let _ = timer_name.SetTrimming(&trim, ellipsis.as_ref());
    }
    a().tf = vec![
        f(12.5, DWRITE_FONT_WEIGHT_MEDIUM, C, None),     // SEG
        f(44.0, DWRITE_FONT_WEIGHT_LIGHT, L, Some(&disp)), // BIG (à esquerda, como no fim do wWinMain do C++)
        f(44.0, DWRITE_FONT_WEIGHT_LIGHT, T, Some(&disp)), // BIGR
        f(84.0, DWRITE_FONT_WEIGHT_LIGHT, C, Some(&disp)), // HUGE
        f(16.0, DWRITE_FONT_WEIGHT_NORMAL, L, None),     // ROW
        f(13.0, DWRITE_FONT_WEIGHT_NORMAL, L, None),     // SUB
        f(15.0, DWRITE_FONT_WEIGHT_MEDIUM, C, None),     // BTN
        f(16.0, DWRITE_FONT_WEIGHT_NORMAL, C, Some(&ic)), // ICON
        f(16.0, DWRITE_FONT_WEIGHT_NORMAL, T, None),     // MONO
        f(11.0, DWRITE_FONT_WEIGHT_BOLD, L, None),       // CITYB
        f(9.0, DWRITE_FONT_WEIGHT_NORMAL, L, None),      // CITYT
        f(12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, C, None),  // DIAL
        f(12.5, DWRITE_FONT_WEIGHT_MEDIUM, C, None),     // CARD
        f(12.0, DWRITE_FONT_WEIGHT_NORMAL, C, None),     // CARDSUB
        f(12.0, DWRITE_FONT_WEIGHT_NORMAL, L, None),     // CARDSUBL
        f(92.0, DWRITE_FONT_WEIGHT_LIGHT, C, Some(&disp)), // TIMER_INPUT
        f(41.0, DWRITE_FONT_WEIGHT_LIGHT, C, Some(&disp)),  // TIMER_DIAL
        f(34.0, DWRITE_FONT_WEIGHT_LIGHT, C, Some(&disp)),  // TIMER_INPUT_SMALL
        f(68.0, DWRITE_FONT_WEIGHT_LIGHT, C, Some(&disp)),  // TIMER_INPUT_MEDIUM
        timer_name,                                       // TIMER_NAME
    ];
}

fn main() {
    if !app2d::init() {
        std::process::exit(1);
    }
    *A.get() = Some(App { tb: 56.0, next_id: 1, file: data_path("relogio.txt"), last_alarm_min: -1, ..Default::default() });
    if let Some(p) = arg_valor("--dados") {
        a().file = p.into();
    }
    if let Some(t) = arg_valor("--aba") {
        a().tab = t.parse().unwrap_or(0);
    }
    // a aba pode vir na linha de comando, por nome: alarme, cronometro ou temporizador (issue #99)
    let cmd: String = std::env::args().skip(1).collect::<Vec<_>>().join(" ").to_lowercase();
    let aba = if cmd.contains("alarme") {
        1
    } else if cmd.contains("cronometro") || cmd.contains("cronômetro") {
        2
    } else if cmd.contains("temporizador") || cmd.contains("timer") {
        3
    } else {
        -1
    };
    if aba >= 0 {
        a().tab = aba;
    }
    // "temporizador=300": já começa um timer de 5 minutos (o Spotlight com a Ilha desligada)
    let segundos = cmd.split_once("temporizador=").and_then(|(_, n)| n.split_whitespace().next()).and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
    MSG_ABA.store(reg_msg("WacOSRelogioAba"), std::sync::atomic::Ordering::Relaxed);
    if !tem_arg("--foto") {
        // uma janela só, como no Mac (e na Calculadora): já aberto, troca para a aba pedida e traz para a frente
        unsafe {
            let _one = comum::windows::Win32::System::Threading::CreateMutexW(None, true, w!("WacOSRelogioUmaJanela"));
            if GetLastError() == ERROR_ALREADY_EXISTS {
                if let Ok(w) = FindWindowW(w!("RelogioJanela"), PCWSTR::null()) {
                    let _ = PostMessageW(w, reg_msg("WacOSRelogioAba"), WPARAM(aba.max(0) as usize), LPARAM(segundos as isize));
                    if !IsWindowVisible(w).as_bool() {
                        let _ = ShowWindow(w, SW_SHOW); // fechado com um timer contando
                    }
                    if IsIconic(w).as_bool() {
                        let _ = ShowWindow(w, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(w);
                }
                std::process::exit(0);
            }
            std::mem::forget(_one);
        }
    }
    load();
    load_recent_timers();
    timer_pedido(segundos);
    update_clock_formats();
    ao_trocar_tema(update_clock_formats);
    set_bar_wanted(52.0);
    let aq = comum::tema::vidro(); // Tahoe e Golden Gate: o desenho novo (barra unificada)
    let Some(h) = create_main("RelogioJanela", &tr("Relógio"), proc_, if aq { 1046 } else { 720 }, if aq { 768 } else { 640 }) else { std::process::exit(1) };
    if bar() > 0.0 {
        a().tb = 52.0;
    }
    unsafe {
        SetTimer(h, 1, 50, None);
    }
    show(h, SW_SHOWNORMAL);
    std::process::exit(run());
}

#[test]
fn spaced_meridiems_keep_the_alarm_in_the_right_half() {
    for text in ["7:30 p. m.", "7:30 P.\u{a0}M.", "7:30 p.\u{202f}m."] {
        assert_eq!(parse_time(text), Some((19, 30)), "{text}");
    }
    assert_eq!(parse_time("12:05 a. m."), Some((0, 5)));
    assert_eq!(parse_time("12:05 p. m."), Some((12, 5)));
}
