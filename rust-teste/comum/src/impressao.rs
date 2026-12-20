//! A folha Imprimir do Mac (feita pelo Shell, shell/src/imprimir.rs) e o que os nossos apps precisam para imprimir
//! com ela sem o PrintDlgEx do Windows: a lista de impressoras, as escolhas (impressora, cópias, páginas, orientação)
//! numa linha de texto, as páginas de um intervalo ("1-3, 5") e o DC da impressora com essas escolhas no DEVMODE.
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Printing::*;

use crate::{from_w, pc, wz};

/// as impressoras instaladas (locais e da rede) e a padrão
pub fn impressoras() -> (Vec<String>, String) {
    let mut v = Vec::new();
    unsafe {
        let (mut prec, mut n) = (0u32, 0u32);
        let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
        let _ = EnumPrintersW(flags, PCWSTR::null(), 4, None, &mut prec, &mut n);
        if prec > 0 {
            let mut buf = vec![0u8; prec as usize];
            if EnumPrintersW(flags, PCWSTR::null(), 4, Some(&mut buf), &mut prec, &mut n).is_ok() {
                let p = buf.as_ptr() as *const PRINTER_INFO_4W;
                for i in 0..n as usize {
                    let nome = (*p.add(i)).pPrinterName;
                    if !nome.is_null() {
                        v.push(from_w(nome.as_wide()));
                    }
                }
            }
        }
        let mut b = [0u16; 512];
        let mut tam = b.len() as u32;
        let padrao = if GetDefaultPrinterW(PWSTR(b.as_mut_ptr()), &mut tam).as_bool() { from_w(&b) } else { String::new() };
        (v, padrao)
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Opcoes {
    pub impressora: String,
    pub copias: u32,
    pub agrupar: bool,
    /// vazio: todas; "sel": a seleção; senão "1-3, 5"
    pub paginas: String,
    pub paisagem: bool,
}
impl Opcoes {
    /// uma linha (o Shell escreve, o app lê): campos separados por TAB
    pub fn linha(&self) -> String {
        format!("{}\t{}\t{}\t{}\t{}", self.impressora, self.copias, self.agrupar as u8, self.paginas, self.paisagem as u8)
    }
    pub fn de_linha(l: &str) -> Option<Opcoes> {
        let p: Vec<&str> = l.trim_end_matches(['\r', '\n']).split('\t').collect();
        if p.len() < 5 || p[0].is_empty() {
            return None;
        }
        Some(Opcoes { impressora: p[0].into(), copias: p[1].parse().unwrap_or(1).max(1), agrupar: p[2] == "1", paginas: p[3].into(), paisagem: p[4] == "1" })
    }
}
/// as páginas (a partir de 0) de um intervalo "1-3, 5" num documento de `total` páginas; vazio = todas
pub fn paginas(faixa: &str, total: u32) -> Vec<u32> {
    let f = faixa.trim();
    if f.is_empty() || f == "sel" {
        return (0..total).collect();
    }
    let mut v = Vec::new();
    for parte in f.split([',', ';']) {
        let parte = parte.trim();
        if parte.is_empty() {
            continue;
        }
        let (a, b) = match parte.split_once(['-', '–']) {
            Some((a, b)) => (a.trim().parse::<u32>().unwrap_or(1), b.trim().parse::<u32>().unwrap_or(total)),
            None => {
                let n = parte.parse::<u32>().unwrap_or(0);
                (n, n)
            }
        };
        for n in a.max(1)..=b.min(total) {
            if !v.contains(&(n - 1)) {
                v.push(n - 1);
            }
        }
    }
    v
}
/// a primeira e a última página de um intervalo (para os diálogos que só têm "De" e "Até")
pub fn de_ate(faixa: &str) -> Option<(u32, u32)> {
    let f = faixa.trim();
    if f.is_empty() || f == "sel" {
        return None;
    }
    let nums: Vec<u32> = f.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse().ok()).collect();
    Some((*nums.iter().min()?, *nums.iter().max()?))
}
/// o DC da impressora com cópias, agrupar e orientação no DEVMODE do driver
pub fn cria_dc(o: &Opcoes) -> Option<HDC> {
    unsafe {
        let nome = wz(&o.impressora);
        let mut hp = HANDLE::default();
        OpenPrinterW(pc(&nome), &mut hp, None).ok()?;
        let tam = DocumentPropertiesW(None, hp, pc(&nome), None, None, 0);
        let mut dm_buf = vec![0u8; tam.max(std::mem::size_of::<DEVMODEW>() as i32) as usize];
        let dm = dm_buf.as_mut_ptr() as *mut DEVMODEW;
        let ok = tam > 0 && DocumentPropertiesW(None, hp, pc(&nome), Some(dm), None, DM_OUT_BUFFER.0) >= 0;
        if ok {
            (*dm).dmFields |= DM_COPIES | DM_COLLATE | DM_ORIENTATION;
            (*dm).Anonymous1.Anonymous1.dmCopies = o.copias.clamp(1, 999) as i16;
            (*dm).dmCollate = if o.agrupar { DMCOLLATE_TRUE } else { DMCOLLATE_FALSE };
            (*dm).Anonymous1.Anonymous1.dmOrientation = if o.paisagem { DMORIENT_LANDSCAPE as i16 } else { DMORIENT_PORTRAIT as i16 };
            let _ = DocumentPropertiesW(None, hp, pc(&nome), Some(dm), Some(dm), DM_IN_BUFFER.0 | DM_OUT_BUFFER.0);
        }
        let _ = ClosePrinter(hp);
        let dc = CreateDCW(windows::core::w!("WINSPOOL"), pc(&nome), PCWSTR::null(), if ok { Some(dm) } else { None });
        (!dc.is_invalid()).then_some(dc)
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn faixas() {
        assert_eq!(paginas("", 3), vec![0, 1, 2]);
        assert_eq!(paginas("1-2, 5", 6), vec![0, 1, 4]);
        assert_eq!(paginas("4-9", 5), vec![3, 4]);
        assert_eq!(de_ate("2-4, 7"), Some((2, 7)));
        let o = Opcoes { impressora: "HP".into(), copias: 2, agrupar: true, paginas: "1-2".into(), paisagem: true };
        assert_eq!(Opcoes::de_linha(&o.linha()), Some(o));
    }
}
