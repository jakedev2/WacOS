//! Smarter matching, extended math, unit/base/color conversions, and direct path/URL answers for Spotlight.
#![allow(dead_code)]

use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AnswerKind {
    Calc,
    DirectUrl,
    DirectPath { is_dir: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstantAnswer {
    pub kind: AnswerKind,
    /// Primary display text (e.g., "30", "22,22 °C", "Open github.com", "C:\\Projects").
    pub display: String,
    /// Canonical value executed or copied on Enter (e.g., "30", "https://github.com", "C:\\Projects").
    pub value: String,
    /// Left-hand expression or secondary path/subtitle.
    pub detail: String,
}

/// Folds Portuguese/Latin accents and lowercases for accent-insensitive matching.
pub fn fold(t: &str) -> String {
    // Keep str::to_lowercase for context-dependent mappings (e.g. Greek final sigma).
    let lower = t.to_lowercase();
    if lower.is_ascii() {
        return lower;
    }
    lower.chars().filter(|&c| c != '\u{307}').map(fold_char).collect()
}

fn fold_char(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        'ş' => 's',
        'ğ' => 'g',
        'ı' => 'i',
        _ => c,
    }
}

fn is_sep(c: char) -> bool {
    matches!(c, ' ' | '-' | '_' | '.' | '/' | '\\')
}

/// Extracts word-start and CamelCase boundaries in the original string alongside folded chars.
fn fold_name(name: &str, chars: &mut Vec<char>, bounds: &mut Vec<bool>, acronym: &mut String) {
    chars.clear();
    bounds.clear();
    acronym.clear();
    let mut prev_is_sep = true;
    let mut prev_is_lower = false;
    for raw in name.chars() {
        let is_upper = raw.is_uppercase();
        for lc in raw.to_lowercase().filter(|&c| c != '\u{307}') {
            let fc = fold_char(lc);
            let bound = (prev_is_sep || (prev_is_lower && is_upper)) && fc.is_alphanumeric();
            chars.push(fc);
            bounds.push(bound);
            if bound {
                acronym.push(fc);
            }
            prev_is_sep = is_sep(fc);
            prev_is_lower = raw.is_lowercase();
        }
    }
}

fn starts_with_chars(hay: &[char], needle: &[char]) -> bool {
    hay.len() >= needle.len() && hay[..needle.len()] == *needle
}

fn find_chars(hay: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Damerau-Levenshtein distance capped at `max_dist = 1` (fast rejection without matrix allocation).
fn edit_distance_le_one(a: &[char], b: &[char]) -> bool {
    let (la, lb) = (a.len(), b.len());
    if la.abs_diff(lb) > 1 {
        return false;
    }
    let mut i = 0;
    let mut j = 0;
    let mut edits = 0;
    while i < la && j < lb {
        if a[i] == b[j] {
            i += 1;
            j += 1;
            continue;
        }
        edits += 1;
        if edits > 1 {
            return false;
        }
        // Check adjacent transposition
        if i + 1 < la && j + 1 < lb && a[i] == b[j + 1] && a[i + 1] == b[j] {
            i += 2;
            j += 2;
        } else if la > lb {
            i += 1;
        } else if lb > la {
            j += 1;
        } else {
            i += 1;
            j += 1;
        }
    }
    if i < la || j < lb {
        edits += 1;
    }
    edits <= 1
}

/// Compact ordered subsequence match: returns true when `q` appears in order within a tight span.
fn compact_subseq(hay: &[char], needle: &[char]) -> bool {
    if needle.len() < 4 || needle.len() > hay.len() {
        return false;
    }
    // Try starting from every matching position of needle[0]
    for (start, &ch) in hay.iter().enumerate() {
        if ch != needle[0] {
            continue;
        }
        let mut qi = 1;
        // A match may skip at most three chars. Never scan the rest of a long name.
        for &hc in hay[start + 1..].iter().take(needle.len() + 2) {
            if hc == needle[qi] {
                qi += 1;
                if qi == needle.len() {
                    return true;
                }
            }
        }
    }
    false
}

/// One folded query per search. Reuse the candidate buffers only within that search.
#[derive(Default)]
pub struct Scorer<'a> {
    text: &'a str,
    query: Vec<char>,
    tokens: Vec<Vec<char>>,
    chars: Vec<char>,
    bounds: Vec<bool>,
    acronym: String,
}

impl<'a> Scorer<'a> {
    pub fn new(folded: &'a str) -> Self {
        let text = folded.trim();
        let tokens = if text.contains(char::is_whitespace) {
            text.split_whitespace().map(|word| word.chars().collect()).collect()
        } else {
            Vec::new()
        };
        Self { text, query: text.chars().collect(), tokens, ..Default::default() }
    }

    pub fn score(&mut self, name: &str) -> i32 {
        if self.query.is_empty() {
            return 0;
        }
        fold_name(name, &mut self.chars, &mut self.bounds, &mut self.acronym);
        rank(self)
    }
}

#[cfg(test)]
fn smart_score(name: &str, fq: &str) -> i32 {
    Scorer::new(fq).score(name)
}

/// Smart name scorer preserving strict ranking order:
/// 130 exact, 110 prefix, 90 word/CamelCase start, 85 multi-token word-start,
/// 80 acronym, 65 multi-token anywhere, 55 substring, 45 single-typo, 40 compact subseq.
fn rank(scorer: &Scorer<'_>) -> i32 {
    let Scorer { chars: nc, bounds, query: qc, tokens, acronym, text, .. } = scorer;
    if nc.is_empty() {
        return 0;
    }
    if nc == qc {
        return 130;
    }
    if starts_with_chars(nc, qc) {
        return 110;
    }
    for (i, &b) in bounds.iter().enumerate().skip(1) {
        if b && starts_with_chars(&nc[i..], qc) {
            return 90;
        }
    }

    // Multi-token query ("vs code", "report b71")
    if tokens.len() >= 2 {
        let mut all_match = true;
        let mut all_word_starts = true;
        for tok in tokens {
            let ws = bounds.iter().enumerate().any(|(i, &b)| b && starts_with_chars(&nc[i..], tok));
            if ws {
                continue;
            }
            all_word_starts = false;
            if find_chars(nc, tok).is_none() {
                all_match = false;
                break;
            }
        }
        if all_match {
            return if all_word_starts { 85 } else { 65 };
        }
        return 0;
    }

    // Acronym match ("vsc" -> "Visual Studio Code")
    if qc.len() >= 2 && acronym.starts_with(*text) {
        return 80;
    }

    // Contiguous substring
    if find_chars(nc, qc).is_some() {
        return 55;
    }

    // Bounded typo tolerance for single tokens >= 4 chars
    if qc.len() >= 4 {
        if edit_distance_le_one(nc, qc) {
            return 45;
        }
        // Also check individual words inside the name of len >= 4
        let mut w_start = None;
        for (i, &c) in nc.iter().enumerate() {
            if c.is_alphanumeric() && !bounds[i] {
                continue;
            }
            if let Some(ws) = w_start.take() {
                let word = &nc[ws..i];
                if word.len() >= 4 && edit_distance_le_one(word, qc) {
                    return 45;
                }
            }
            if c.is_alphanumeric() {
                w_start = Some(i);
            }
        }
        if let Some(ws) = w_start {
            let word = &nc[ws..];
            if word.len() >= 4 && edit_distance_le_one(word, qc) {
                return 45;
            }
        }
        if compact_subseq(nc, qc) {
            return 40;
        }
    }
    0
}

// ---- formatting helpers ----
pub fn format_number(v: f64) -> Option<String> {
    if !v.is_finite() {
        return None;
    }
    let clean = if v.abs() < 1e-12 { 0.0 } else { v };
    let mut t = if clean.abs() >= 1e10 {
        format!("{clean:.6e}")
    } else {
        let mut s = format!("{clean:.10}");
        if s.contains('.') {
            s = s.trim_end_matches('0').trim_end_matches('.').to_string();
        }
        s
    };
    if t == "-0" {
        t = "0".into();
    }
    Some(t.replace('.', ","))
}

fn parse_num_token(s: &str) -> Option<f64> {
    let norm = s.trim().replace(',', ".");
    if norm.is_empty() {
        return None;
    }
    norm.parse::<f64>().ok().filter(|v| v.is_finite())
}

// ---- A. Extended calculator ----
struct Calc<'a> {
    p: &'a [char],
    i: usize,
    ok: bool,
    had_op_or_fn: bool,
    /// nível de recursão: muitos "(" ou "-" colados estouravam a pilha
    depth: u32,
}
/// além disso a conta é recusada (sem resultado), em vez de estourar a pilha
const CALC_MAX_DEPTH: u32 = 64;

impl Calc<'_> {
    fn c(&self) -> char {
        self.p.get(self.i).copied().unwrap_or('\0')
    }
    fn ws(&mut self) {
        while self.c().is_whitespace() {
            self.i += 1;
        }
    }
    fn ident(&mut self) -> String {
        let start = self.i;
        while self.c().is_ascii_alphabetic() || self.c() == '_' {
            self.i += 1;
        }
        self.p[start..self.i].iter().collect::<String>().to_ascii_lowercase()
    }
    /// entra num nível; false = fundo demais: a conta inteira falha e o resto da entrada é pulado
    fn enter(&mut self) -> bool {
        if self.depth >= CALC_MAX_DEPTH {
            self.ok = false;
            self.i = self.p.len();
            return false;
        }
        self.depth += 1;
        true
    }
    fn primary(&mut self) -> f64 {
        if !self.enter() {
            return 0.0;
        }
        let v = self.primary_in();
        self.depth -= 1;
        v
    }
    fn primary_in(&mut self) -> f64 {
        self.ws();
        match self.c() {
            '(' => {
                self.i += 1;
                let v = self.expr();
                self.ws();
                if self.c() == ')' {
                    self.i += 1;
                } else {
                    self.ok = false;
                }
                return v;
            }
            '-' => {
                self.i += 1;
                self.had_op_or_fn = true;
                return -self.primary();
            }
            '+' => {
                self.i += 1;
                self.had_op_or_fn = true;
                return self.primary();
            }
            _ => {}
        }
        if self.c().is_ascii_alphabetic() {
            let name = self.ident();
            self.ws();
            if self.c() == '(' {
                self.i += 1;
                let arg = self.expr();
                self.ws();
                if self.c() == ')' {
                    self.i += 1;
                } else {
                    self.ok = false;
                }
                self.had_op_or_fn = true;
                return match name.as_str() {
                    "sqrt" if arg >= 0.0 => arg.sqrt(),
                    "abs" => arg.abs(),
                    "sin" => arg.sin(),
                    "cos" => arg.cos(),
                    "tan" => arg.tan(),
                    "log" | "log10" if arg > 0.0 => arg.log10(),
                    "ln" if arg > 0.0 => arg.ln(),
                    "round" => arg.round(),
                    "floor" => arg.floor(),
                    "ceil" => arg.ceil(),
                    _ => {
                        self.ok = false;
                        0.0
                    }
                };
            }
            self.had_op_or_fn = true;
            return match name.as_str() {
                "pi" => std::f64::consts::PI,
                "e" => std::f64::consts::E,
                _ => {
                    self.ok = false;
                    0.0
                }
            };
        }
        let mut t = String::new();
        while self.c().is_ascii_digit() || self.c() == '.' || self.c() == ',' {
            t.push(if self.c() == ',' { '.' } else { self.c() });
            self.i += 1;
        }
        if t.is_empty() {
            self.ok = false;
            return 0.0;
        }
        let mut v: f64 = t.parse().unwrap_or_else(|_| {
            self.ok = false;
            0.0
        });
        self.ws();
        if self.c() == '%' {
            self.i += 1;
            self.had_op_or_fn = true;
            v /= 100.0;
        }
        v
    }
    fn pow(&mut self) -> f64 {
        if !self.enter() {
            return 0.0;
        }
        let v = self.pow_in();
        self.depth -= 1;
        v
    }
    fn pow_in(&mut self) -> f64 {
        let b = self.primary();
        self.ws();
        if self.c() == '^' {
            self.i += 1;
            self.had_op_or_fn = true;
            return b.powf(self.pow());
        }
        b
    }
    fn term(&mut self) -> f64 {
        let mut v = self.pow();
        loop {
            self.ws();
            match self.c() {
                '*' | 'x' | '×' => {
                    // Reject 'x' when immediately followed by digits/letters like "hx" or "x11" unless preceded by space/number
                    if self.c() == 'x' {
                        let next = self.p.get(self.i + 1).copied().unwrap_or('\0');
                        if next.is_ascii_alphabetic() {
                            return v;
                        }
                    }
                    self.i += 1;
                    self.had_op_or_fn = true;
                    v *= self.pow();
                }
                '/' | '÷' => {
                    self.i += 1;
                    self.had_op_or_fn = true;
                    let dd = self.pow();
                    if dd == 0.0 {
                        self.ok = false;
                    } else {
                        v /= dd;
                    }
                }
                _ => return v,
            }
        }
    }
    fn expr(&mut self) -> f64 {
        let mut v = self.term();
        loop {
            self.ws();
            match self.c() {
                '+' => {
                    self.i += 1;
                    self.had_op_or_fn = true;
                    let rhs = self.percent_or_term(v);
                    v += rhs;
                }
                '-' => {
                    self.i += 1;
                    self.had_op_or_fn = true;
                    let rhs = self.percent_or_term(v);
                    v -= rhs;
                }
                _ => return v,
            }
        }
    }
    /// Handles `150 + 15%` -> adds `15% of 150 = 22.5` when trailing `%` stands as a plain additive term.
    fn percent_or_term(&mut self, base: f64) -> f64 {
        let save_i = self.i;
        let save_ok = self.ok;
        self.ws();
        let mut num_s = String::new();
        let mut k = self.i;
        while k < self.p.len() && (self.p[k].is_ascii_digit() || self.p[k] == '.' || self.p[k] == ',') {
            num_s.push(if self.p[k] == ',' { '.' } else { self.p[k] });
            k += 1;
        }
        if !num_s.is_empty() && k < self.p.len() && self.p[k] == '%' {
            let mut after = k + 1;
            while after < self.p.len() && self.p[after].is_whitespace() {
                after += 1;
            }
            if after == self.p.len() || matches!(self.p[after], ')' | '+' | '-') {
                if let Ok(pct) = num_s.parse::<f64>() {
                    self.i = k + 1;
                    return base * (pct / 100.0);
                }
            }
        }
        self.i = save_i;
        self.ok = save_ok;
        self.term()
    }
}

pub fn eval_math(q: &str) -> Option<String> {
    let trimmed = q.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Natural percentage phrase: "20% of 150" / "20% de 150"
    let low = trimmed.to_ascii_lowercase();
    for sep in ["% of ", "% de "] {
        if let Some((lhs, rhs)) = low.split_once(sep) {
            if let (Some(pct), Some(base)) = (parse_num_token(lhs), parse_num_token(rhs)) {
                return format_number(base * (pct / 100.0));
            }
        }
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let mut c = Calc { p: &chars, i: 0, ok: true, had_op_or_fn: false, depth: 0 };
    let v = c.expr();
    c.ws();
    if !c.ok || !c.had_op_or_fn || c.i < chars.len() {
        return None;
    }
    format_number(v)
}

// ---- B. Offline unit conversions ----
#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Len,
    Mass,
    Temp,
    Data,
    Time,
    Speed,
    Vol,
}

struct UnitDef {
    family: Family,
    factor: f64,
    label: &'static str,
}

fn unit_def(u: &str) -> Option<UnitDef> {
    let k = u.trim().to_ascii_lowercase();
    match k.as_str() {
        // Length -> meters
        "mm" | "millimeter" | "millimeters" => Some(UnitDef { family: Family::Len, factor: 0.001, label: "mm" }),
        "cm" | "centimeter" | "centimeters" => Some(UnitDef { family: Family::Len, factor: 0.01, label: "cm" }),
        "m" | "meter" | "meters" | "metro" | "metros" => Some(UnitDef { family: Family::Len, factor: 1.0, label: "m" }),
        "km" | "kilometer" | "kilometers" => Some(UnitDef { family: Family::Len, factor: 1000.0, label: "km" }),
        "in" | "inch" | "inches" | "pol" => Some(UnitDef { family: Family::Len, factor: 0.0254, label: "in" }),
        "ft" | "foot" | "feet" | "pe" | "pes" => Some(UnitDef { family: Family::Len, factor: 0.3048, label: "ft" }),
        "yd" | "yard" | "yards" => Some(UnitDef { family: Family::Len, factor: 0.9144, label: "yd" }),
        "mi" | "mile" | "miles" | "milha" | "milhas" => Some(UnitDef { family: Family::Len, factor: 1609.344, label: "mi" }),

        // Mass -> grams
        "mg" => Some(UnitDef { family: Family::Mass, factor: 0.001, label: "mg" }),
        "g" | "gram" | "grams" | "grama" | "gramas" => Some(UnitDef { family: Family::Mass, factor: 1.0, label: "g" }),
        "kg" | "kilogram" | "kilograms" => Some(UnitDef { family: Family::Mass, factor: 1000.0, label: "kg" }),
        "oz" | "ounce" | "ounces" => Some(UnitDef { family: Family::Mass, factor: 28.349523125, label: "oz" }),
        "lb" | "lbs" | "pound" | "pounds" | "libra" | "libras" => Some(UnitDef { family: Family::Mass, factor: 453.59237, label: "lb" }),

        // Temperature
        "c" | "°c" | "celsius" => Some(UnitDef { family: Family::Temp, factor: 0.0, label: "°C" }),
        "f" | "°f" | "fahrenheit" => Some(UnitDef { family: Family::Temp, factor: 1.0, label: "°F" }),
        "k" | "kelvin" => Some(UnitDef { family: Family::Temp, factor: 2.0, label: "K" }),

        // Data -> bytes
        "b" | "byte" | "bytes" => Some(UnitDef { family: Family::Data, factor: 1.0, label: "B" }),
        "kb" => Some(UnitDef { family: Family::Data, factor: 1_000.0, label: "KB" }),
        "mb" => Some(UnitDef { family: Family::Data, factor: 1_000_000.0, label: "MB" }),
        "gb" => Some(UnitDef { family: Family::Data, factor: 1_000_000_000.0, label: "GB" }),
        "tb" => Some(UnitDef { family: Family::Data, factor: 1_000_000_000_000.0, label: "TB" }),
        "kib" => Some(UnitDef { family: Family::Data, factor: 1024.0, label: "KiB" }),
        "mib" => Some(UnitDef { family: Family::Data, factor: 1_048_576.0, label: "MiB" }),
        "gib" => Some(UnitDef { family: Family::Data, factor: 1_073_741_824.0, label: "GiB" }),
        "tib" => Some(UnitDef { family: Family::Data, factor: 1_099_511_627_776.0, label: "TiB" }),

        // Time -> seconds
        "ms" => Some(UnitDef { family: Family::Time, factor: 0.001, label: "ms" }),
        "s" | "sec" | "secs" | "seg" => Some(UnitDef { family: Family::Time, factor: 1.0, label: "s" }),
        "min" | "mins" | "minute" | "minutes" => Some(UnitDef { family: Family::Time, factor: 60.0, label: "min" }),
        "h" | "hr" | "hrs" | "hour" | "hours" | "hora" | "horas" => Some(UnitDef { family: Family::Time, factor: 3600.0, label: "h" }),
        "d" | "day" | "days" | "dia" | "dias" => Some(UnitDef { family: Family::Time, factor: 86400.0, label: "d" }),
        "w" | "wk" | "wks" | "week" | "weeks" => Some(UnitDef { family: Family::Time, factor: 604800.0, label: "w" }),

        // Speed -> m/s
        "m/s" | "mps" => Some(UnitDef { family: Family::Speed, factor: 1.0, label: "m/s" }),
        "km/h" | "kph" | "kmh" => Some(UnitDef { family: Family::Speed, factor: 1.0 / 3.6, label: "km/h" }),
        "mph" => Some(UnitDef { family: Family::Speed, factor: 0.44704, label: "mph" }),

        // Volume -> ml
        "ml" => Some(UnitDef { family: Family::Vol, factor: 1.0, label: "ml" }),
        "l" | "liter" | "liters" | "litro" | "litros" => Some(UnitDef { family: Family::Vol, factor: 1000.0, label: "L" }),
        "floz" => Some(UnitDef { family: Family::Vol, factor: 29.5735295625, label: "fl oz" }),
        "cup" | "cups" => Some(UnitDef { family: Family::Vol, factor: 236.5882365, label: "cups" }),
        "gal" | "gallon" | "gallons" => Some(UnitDef { family: Family::Vol, factor: 3785.411784, label: "gal" }),
        _ => None,
    }
}

fn split_leading_number(s: &str) -> Option<(f64, &str)> {
    let s = s.trim();
    let mut idx = 0;
    for (i, c) in s.char_indices() {
        if (i == 0 && (c == '-' || c == '+')) || c.is_ascii_digit() || c == '.' || c == ',' {
            idx = i + c.len_utf8();
        } else {
            break;
        }
    }
    if idx == 0 {
        return None;
    }
    let val = parse_num_token(&s[..idx])?;
    Some((val, s[idx..].trim()))
}

pub fn eval_unit(q: &str) -> Option<InstantAnswer> {
    let (val, rest) = split_leading_number(q)?;
    let low = rest.to_ascii_lowercase();
    let mut split = None;
    for sep in [" to ", " in ", " -> ", " para ", " em "] {
        if let Some((a, b)) = low.split_once(sep) {
            split = Some((a.trim(), b.trim()));
            break;
        }
    }
    let (from_s, to_s) = split?;
    let from = unit_def(from_s)?;
    let to = unit_def(to_s)?;
    if from.family != to.family {
        return None;
    }
    let out = if from.family == Family::Temp {
        let celsius = match from.label {
            "°C" => val,
            "°F" => (val - 32.0) * 5.0 / 9.0,
            _ => val - 273.15,
        };
        match to.label {
            "°C" => celsius,
            "°F" => celsius * 9.0 / 5.0 + 32.0,
            _ => celsius + 273.15,
        }
    } else {
        val * from.factor / to.factor
    };
    let num_s = format_number(out)?;
    let display = format!("{num_s} {}", to.label);
    Some(InstantAnswer { kind: AnswerKind::Calc, display: display.clone(), value: display, detail: q.trim().to_string() })
}

// ---- C. Base conversions (hex / bin / dec) ----
pub fn eval_base(q: &str) -> Option<InstantAnswer> {
    let t = q.trim();
    let low = t.to_ascii_lowercase();
    let (lhs, target) = if let Some((a, b)) = low.split_once(" to ").or_else(|| low.split_once(" in ")).or_else(|| low.split_once(" -> ")).or_else(|| low.split_once(" para ")) {
        (a.trim(), Some(b.trim()))
    } else if low.starts_with("0x") || low.starts_with("0b") {
        (low.as_str(), Some("dec"))
    } else {
        return None;
    };

    let val = if let Some(h) = lhs.strip_prefix("0x") {
        u64::from_str_radix(h, 16).ok()?
    } else if let Some(b) = lhs.strip_prefix("0b") {
        u64::from_str_radix(b, 2).ok()?
    } else {
        lhs.parse::<u64>().ok()?
    };

    let out = match target? {
        "dec" | "decimal" | "10" => val.to_string(),
        "hex" | "hexadecimal" | "16" => format!("0x{val:X}"),
        "bin" | "binary" | "binario" | "2" => format!("0b{val:b}"),
        _ => return None,
    };
    Some(InstantAnswer { kind: AnswerKind::Calc, display: out.clone(), value: out, detail: t.to_string() })
}

// ---- D. Hex color conversions ----
pub fn eval_color(q: &str) -> Option<InstantAnswer> {
    let t = q.trim();
    let hex = t.strip_prefix('#')?;
    let (r, g, b) = if hex.len() == 3 && hex.bytes().all(|x| x.is_ascii_hexdigit()) {
        let d = |i| u8::from_str_radix(&hex[i..i + 1], 16).unwrap() * 17;
        (d(0), d(1), d(2))
    } else if hex.len() == 6 && hex.bytes().all(|x| x.is_ascii_hexdigit()) {
        (u8::from_str_radix(&hex[0..2], 16).unwrap(), u8::from_str_radix(&hex[2..4], 16).unwrap(), u8::from_str_radix(&hex[4..6], 16).unwrap())
    } else {
        return None;
    };
    let (rf, gf, bf) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) / 2.0;
    let (h, s) = if (max - min).abs() < 1e-9 {
        (0.0, 0.0)
    } else {
        let d = max - min;
        let sat = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
        let mut hue = if (max - rf).abs() < 1e-9 {
            (gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }
        } else if (max - gf).abs() < 1e-9 {
            (bf - rf) / d + 2.0
        } else {
            (rf - gf) / d + 4.0
        };
        hue /= 6.0;
        (hue * 360.0, sat)
    };
    let rgb = format!("rgb({r}, {g}, {b})");
    let display = format!("{rgb} · hsl({}°, {}%, {}%)", h.round() as i32, (s * 100.0).round() as i32, (l * 100.0).round() as i32);
    Some(InstantAnswer { kind: AnswerKind::Calc, display, value: rgb, detail: t.to_string() })
}

// ---- E. Direct path & env expansion ----
fn expand_env_vars(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(a) = rest.find('%') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        if let Some(b) = after.find('%') {
            let var = &after[..b];
            if !var.is_empty() {
                if let Ok(val) = std::env::var(var) {
                    out.push_str(&val);
                    rest = &after[b + 1..];
                    continue;
                }
            }
        }
        out.push('%');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// o caminho existe (e é pasta)? Na rede a resposta de um servidor desligado leva segundos e isto roda a cada letra, na
/// thread da interface: a pergunta vai para outra thread e, se demorar, fica guardada para a próxima letra
fn existe(caminho: &str) -> Option<bool> {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};
    type Resposta = (String, Option<bool>, Instant);
    static VISTO: std::sync::Mutex<Vec<Resposta>> = std::sync::Mutex::new(Vec::new());
    static ABERTAS: AtomicU32 = AtomicU32::new(0);
    fn olha(c: &str) -> Option<bool> {
        std::fs::metadata(c).ok().map(|m| m.is_dir())
    }
    if !de_rede(caminho) {
        return olha(caminho);
    }
    if caminho.starts_with(r"\\") && caminho[2..].split('\\').filter(|p| !p.is_empty()).count() < 2 {
        return None; // só o nome do servidor, ainda sendo digitado: não há pasta para abrir
    }
    {
        let mut v = VISTO.lock().unwrap_or_else(|e| e.into_inner());
        v.retain(|r| r.2.elapsed() < Duration::from_secs(15));
        if let Some(r) = v.iter().find(|r| r.0 == caminho) {
            return r.1;
        }
    }
    if ABERTAS.load(Ordering::SeqCst) >= 4 {
        return None;
    }
    ABERTAS.fetch_add(1, Ordering::SeqCst);
    let (tx, rx) = std::sync::mpsc::channel();
    let c = caminho.to_string();
    std::thread::spawn(move || {
        let r = olha(&c);
        VISTO.lock().unwrap_or_else(|e| e.into_inner()).push((c, r, Instant::now()));
        ABERTAS.fetch_sub(1, Ordering::SeqCst);
        let _ = tx.send(r);
    });
    rx.recv_timeout(Duration::from_millis(150)).ok().flatten()
}
fn de_rede(caminho: &str) -> bool {
    if caminho.starts_with(r"\\") {
        return true;
    }
    let raiz: Vec<u16> = caminho.chars().take(2).chain("\\\0".chars()).map(|c| c as u16).collect();
    // 4 = DRIVE_REMOTE (a letra de uma pasta da rede)
    caminho.as_bytes().get(1) == Some(&b':') && unsafe { comum::windows::Win32::Storage::FileSystem::GetDriveTypeW(comum::windows::core::PCWSTR(raiz.as_ptr())) } == 4
}

pub fn eval_path(q: &str) -> Option<InstantAnswer> {
    let t = q.trim().trim_matches('"');
    if t.is_empty() {
        return None;
    }
    let looks_like_path = (t.len() >= 3 && t.as_bytes()[0].is_ascii_alphabetic() && t.as_bytes()[1] == b':' && matches!(t.as_bytes()[2], b'\\' | b'/'))
        || t.starts_with(r"\\")
        || t == "~"
        || t.starts_with("~/")
        || t.starts_with(r"~\")
        || (t.starts_with('%') && t[1..].contains('%'));
    if !looks_like_path {
        return None;
    }
    let mut resolved = expand_env_vars(t).replace('/', "\\");
    if resolved == "~" || resolved.starts_with(r"~\") {
        let home = std::env::var("USERPROFILE").ok()?;
        resolved = if resolved == "~" { home } else { format!("{}{}", home.trim_end_matches('\\'), &resolved[1..]) };
    }
    let p = Path::new(&resolved);
    let is_dir = existe(&resolved)?;
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| resolved.clone());
    let detail = p.parent().map(|par| par.to_string_lossy().into_owned()).filter(|d| !d.is_empty()).unwrap_or_else(|| resolved.clone());
    Some(InstantAnswer { kind: AnswerKind::DirectPath { is_dir }, display: name, value: resolved, detail })
}

// ---- F. Direct URL ----
pub fn eval_url(q: &str) -> Option<InstantAnswer> {
    let t = q.trim();
    if t.is_empty() || t.chars().any(char::is_whitespace) || t.contains('\\') {
        return None;
    }
    let low = t.to_ascii_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") {
        let host = t.split("://").nth(1).unwrap_or(t);
        if host.is_empty() {
            return None;
        }
        return Some(InstantAnswer { kind: AnswerKind::DirectUrl, display: t.to_string(), value: t.to_string(), detail: String::new() });
    }
    if let Some(after) = low.strip_prefix("localhost:") {
        let port: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !port.is_empty() {
            let url = format!("http://{t}");
            return Some(InstantAnswer { kind: AnswerKind::DirectUrl, display: t.to_string(), value: url, detail: String::new() });
        }
    }
    let (host, _) = t.split_once('/').unwrap_or((t, ""));
    let host_no_port = host.split(':').next().unwrap_or(host);
    let (_, tld) = host_no_port.rsplit_once('.')?;
    let tld_l = tld.to_ascii_lowercase();
    const TLDS: &[&str] = &["com", "org", "net", "io", "dev", "ai", "app", "rs", "ca", "br", "uk", "de", "gov", "edu", "me", "co", "gg", "tv"];
    if host_no_port.len() > 3 && !host_no_port.starts_with('.') && TLDS.contains(&tld_l.as_str()) && host_no_port.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')) {
        let url = format!("https://{t}");
        return Some(InstantAnswer { kind: AnswerKind::DirectUrl, display: t.to_string(), value: url, detail: String::new() });
    }
    None
}

pub fn instant_answer(raw_query: &str) -> Option<InstantAnswer> {
    let q = raw_query.trim();
    if q.is_empty() {
        return None;
    }
    if let Some(ans) = eval_color(q) {
        return Some(ans);
    }
    if let Some(ans) = eval_base(q) {
        return Some(ans);
    }
    if let Some(ans) = eval_unit(q) {
        return Some(ans);
    }
    if let Some(ans) = eval_path(q) {
        return Some(ans);
    }
    if let Some(ans) = eval_url(q) {
        return Some(ans);
    }
    if let Some(math) = eval_math(q) {
        return Some(InstantAnswer { kind: AnswerKind::Calc, display: math.clone(), value: math, detail: q.to_string() });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successive_candidates_do_not_share_boundaries_or_acronyms() {
        let mut scorer = Scorer::new("  vsc  ");
        for (name, expected) in [("VisualStudioCode", 80), ("", 0), ("V", 0), ("VSC", 130), ("中文", 0), ("Visual Studio Code", 80)] {
            assert_eq!(scorer.score(name), expected, "{name}");
        }
        let mut words = Scorer::new("code\t  visual");
        assert_eq!(words.score("Visual Studio Code"), 85);
        assert_eq!(words.score("Code"), 0);
        assert_eq!(words.score("xVisual xcode"), 65);
        assert_eq!(Scorer::new("  ").score("A"), 0);
    }

    #[test]
    fn folding_and_compact_match_limits() {
        assert_eq!(fold("ÁÀÂÃÄÉÈÊËÍÌÎÏÓÒÔÕÖÚÙÛÜÇÑŞĞıİ"), "aaaaaeeeeiiiiooooouuuucnsgii");
        assert_eq!(fold("ΟΣ 中文"), "ος 中文");
        assert_eq!(smart_score("中文输入法", "中文"), 110);
        let query: Vec<_> = "abcd".chars().collect();
        assert!(compact_subseq(&"a123bcd".chars().collect::<Vec<_>>(), &query));
        assert!(!compact_subseq(&"a1234bcd".chars().collect::<Vec<_>>(), &query));
        assert!(compact_subseq(&"a1234a123bcd".chars().collect::<Vec<_>>(), &query));
    }

    #[test]
    fn smart_score_ranks_exact_prefix_word_camel_acronym_multi_typo() {
        assert!(smart_score("Safari", "safari") == 130);
        assert!(smart_score("Safari Technology Preview", "safari") == 110);
        assert!(smart_score("Visual Studio Code", "studio") == 90);
        assert!(smart_score("VisualStudio", "studio") == 90);
        assert!(smart_score("Visual Studio Code", "vsc") == 80);
        assert!(smart_score("Visual Studio Code", "code visual") == 85);
        assert!(smart_score("Spotify", "spotfy") >= 40);
        assert!(smart_score("Discord", "discrd") >= 40);
        assert_eq!(smart_score("Calculator", "zzzz"), 0);
        assert!(smart_score("Configurações", &fold("configuracoes")) == 130);
    }

    #[test]
    fn math_deep_nesting_has_no_result() {
        assert!(eval_math(&"(".repeat(100_000)).is_none());
        assert!(eval_math(&format!("{}1", "-".repeat(100_000))).is_none());
        assert!(eval_math(&format!("{}1", "2^".repeat(100_000))).is_none());
        assert_eq!(eval_math("((1+2))*3").as_deref(), Some("9"));
    }
    #[test]
    fn math_extended_and_natural_percent() {
        assert_eq!(eval_math("2+2").as_deref(), Some("4"));
        assert_eq!(eval_math("sqrt(144)").as_deref(), Some("12"));
        assert_eq!(eval_math("20% of 150").as_deref(), Some("30"));
        assert_eq!(eval_math("20% de 150").as_deref(), Some("30"));
        assert_eq!(eval_math("150 + 15%").as_deref(), Some("172,5"));
        assert_eq!(eval_math("200 - 10%").as_deref(), Some("180"));
        assert_eq!(eval_math("42"), None);
        assert!(eval_math("pi * 2").unwrap().starts_with("6,28318"));
    }

    #[test]
    fn unit_conversions_cover_families() {
        assert_eq!(eval_unit("72 f to c").unwrap().display, "22,2222222222 °C");
        assert_eq!(eval_unit("100 c to f").unwrap().display, "212 °F");
        assert_eq!(eval_unit("16 gb in mib").unwrap().value, "15258,7890625 MiB");
        assert_eq!(eval_unit("10 km to m").unwrap().display, "10000 m");
        assert_eq!(eval_unit("2 h to min").unwrap().display, "120 min");
        assert_eq!(eval_unit("10 kg to lb").unwrap().display, "22,0462262185 lb");
        assert_eq!(eval_unit("2 l to ml").unwrap().display, "2000 ml");
        assert_eq!(eval_unit("100 km/h to mph").unwrap().display, "62,1371192237 mph");
        assert!(eval_unit("10 kg to km").is_none());
    }

    #[test]
    fn base_and_color_answers() {
        assert_eq!(eval_base("0xff").unwrap().display, "255");
        assert_eq!(eval_base("255 to hex").unwrap().display, "0xFF");
        assert_eq!(eval_base("10 to bin").unwrap().display, "0b1010");
        assert_eq!(eval_base("0b1010 to dec").unwrap().display, "10");
        let col = eval_color("#ff0000").unwrap();
        assert_eq!(col.value, "rgb(255, 0, 0)");
        assert!(col.display.contains("hsl(0°, 100%, 50%)"));
    }

    #[test]
    fn direct_url_and_existing_path() {
        let u1 = eval_url("github.com/renzyxreal/WacOS").unwrap();
        assert_eq!(u1.kind, AnswerKind::DirectUrl);
        assert_eq!(u1.value, "https://github.com/renzyxreal/WacOS");

        let u2 = eval_url("localhost:3000/test").unwrap();
        assert_eq!(u2.value, "http://localhost:3000/test");

        assert!(eval_url("hello world.com").is_none());

        let tmp = std::env::temp_dir();
        let p = eval_path(&tmp.to_string_lossy()).unwrap();
        assert_eq!(p.kind, AnswerKind::DirectPath { is_dir: true });
        assert!(eval_path(r"Z:\definitely_not_a_real_path_987654321").is_none());
    }
}

#[cfg(test)]
mod fold_turco {
    use super::*;
    #[test]
    fn i_com_ponto_e_letras_do_turco() {
        assert_eq!(fold("İnternet"), "internet");
        assert_eq!(fold("Işık Ağı ŞEKİL"), "isik agi sekil");
        assert!(smart_score("İletişim", "ileti") > 0);
    }
}
