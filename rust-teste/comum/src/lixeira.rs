//! Esvaziar a Lixeira sem prender a interface do Finder ou do Dock (#1527).
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::{HRESULT, PCWSTR};
use windows::Win32::Foundation::{ERROR_CANCELLED, E_ABORT};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{SHEmptyRecycleBinW, SHQueryRecycleBinW, SHQUERYRBINFO};

static OCUPADA: AtomicBool = AtomicBool::new(false);

#[derive(Debug, PartialEq)]
pub enum Resultado {
    Esvaziada,
    SemAcao,
    Falha,
}

pub fn em_andamento() -> bool {
    OCUPADA.load(Ordering::Relaxed)
}

fn itens() -> Option<i64> {
    let mut q = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut q) }.ok()?;
    Some(q.i64NumItems)
}

fn executar(
    consultar: impl Fn() -> Option<i64>,
    preparar: impl FnOnce() -> Option<u32>,
    apagar: impl FnOnce(u32) -> Result<(), HRESULT>,
) -> Resultado {
    if consultar() == Some(0) {
        return Resultado::SemAcao;
    }
    let Some(flags) = preparar() else {
        return Resultado::SemAcao;
    };
    match apagar(flags) {
        Err(e) if e == E_ABORT || e == HRESULT::from_win32(ERROR_CANCELLED.0) => Resultado::SemAcao,
        Err(_) => Resultado::Falha,
        // O Windows pode retornar sucesso mesmo com itens presos. Não repetir a exclusão:
        // os itens restantes também podem ter chegado depois da confirmação.
        Ok(()) if consultar().is_some_and(|n| n > 0) => Resultado::Falha,
        Ok(()) => Resultado::Esvaziada,
    }
}

/// As duas funções rodam fora da interface. Se o Finder delegar ao Shell,
/// preparar retorna None. Sem janela dona para não bloquear a janela do Finder.
pub fn esvaziar(
    preparar: impl FnOnce() -> Option<u32> + Send + 'static,
    concluir: impl FnOnce(Resultado) + Send + 'static,
) -> std::io::Result<()> {
    if OCUPADA.swap(true, Ordering::Relaxed) {
        return Ok(());
    }
    let worker = std::thread::Builder::new().spawn(move || {
        let resultado = unsafe {
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                Resultado::Falha
            } else {
                let r = executar(itens, preparar, |flags| {
                    SHEmptyRecycleBinW(None, PCWSTR::null(), flags).map_err(|e| e.code())
                });
                CoUninitialize();
                r
            }
        };
        OCUPADA.store(false, Ordering::Relaxed);
        concluir(resultado);
    });
    if worker.is_err() {
        OCUPADA.store(false, Ordering::Relaxed);
    }
    worker.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::E_FAIL;

    #[test]
    fn vazia_ou_delegada_nao_apaga() {
        assert_eq!(
            executar(|| Some(0), || panic!(), |_| panic!()),
            Resultado::SemAcao
        );
        assert_eq!(
            executar(|| Some(3), || None, |_| panic!()),
            Resultado::SemAcao
        );
    }

    #[test]
    fn distingue_falha_parcial_erro_e_cancelamento() {
        let run = |r| executar(|| Some(2), || Some(0), |_| r);
        assert_eq!(run(Ok(())), Resultado::Falha);
        assert_eq!(run(Err(E_FAIL)), Resultado::Falha);
        assert_eq!(run(Err(E_ABORT)), Resultado::SemAcao);
        assert_eq!(
            run(Err(HRESULT::from_win32(ERROR_CANCELLED.0))),
            Resultado::SemAcao
        );
    }

    #[test]
    fn consulta_depois_de_apagar_uma_vez() {
        let itens = std::cell::Cell::new(10);
        let r = executar(
            || Some(itens.get()),
            || Some(42),
            |flags| {
                assert_eq!(flags, 42);
                assert_eq!(itens.replace(0), 10);
                Ok(())
            },
        );
        assert_eq!(r, Resultado::Esvaziada);
    }
}
