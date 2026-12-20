//! A resposta digitada no banner do WacOS (toast com <input type="text">) entregue ao app de verdade: o toast do
//! Windows continua vivo fora da tela (notificacoes.rs o tira de lá), então a UI Automation escreve o texto no campo
//! dele (ValuePattern) e aperta o botão de enviar (Invoke). O app recebe a ativação com a resposta como se o usuário
//! tivesse digitado no toast do Windows. Se o toast já sumiu (foi para a Central de Ações) ou é de outra notificação,
//! devolve false e quem chamou faz o de antes (texto na área de transferência e o app abre).
#![allow(dead_code)]

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::WindowsAndMessaging::IsWindow;

use crate::log;

fn botao_de_fechar(n: &str) -> bool {
    let l = n.to_lowercase();
    ["close", "dismiss", "fechar", "descartar", "settings", "configura", "more", "mais", "schließen", "cerrar", "fermer", "chiudi"].iter().any(|p| l.contains(p))
}
/// numa thread: escreve `texto` no campo do toast `toast` (se for o da notificação de título `titulo`) e envia
pub fn responder(toast: isize, titulo: &str, texto: &str) -> bool {
    let h = HWND(toast as *mut _);
    unsafe {
        if toast == 0 || !IsWindow(h).as_bool() {
            return false;
        }
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let r = (|| -> Option<bool> {
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
            let raiz = uia.ElementFromHandle(h).ok()?;
            let tudo = raiz.FindAll(TreeScope_Descendants, &uia.CreateTrueCondition().ok()?).ok()?;
            let mut campo = None;
            let mut botoes = Vec::new();
            let mut tem_titulo = titulo.trim().is_empty();
            for i in 0..tudo.Length().unwrap_or(0) {
                let Ok(e) = tudo.GetElement(i) else { continue };
                let tipo = e.CurrentControlType().unwrap_or_default();
                let nome = e.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                if !tem_titulo && !titulo.is_empty() && nome.contains(titulo.trim()) {
                    tem_titulo = true;
                }
                if tipo == UIA_EditControlTypeId && campo.is_none() {
                    campo = Some(e);
                } else if tipo == UIA_ButtonControlTypeId && campo.is_some() && !botao_de_fechar(&nome) {
                    botoes.push(e);
                }
            }
            if !tem_titulo {
                return Some(false); // o toast fora da tela é de outra notificação
            }
            let campo = campo?;
            let v = campo.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok()?;
            v.SetValue(&BSTR::from(texto)).ok()?;
            std::thread::sleep(std::time::Duration::from_millis(80));
            // o botão logo depois do campo (o de enviar, hint-inputId); sem botão, Enter no campo não dá pela UIA
            let b = botoes.first()?;
            let inv = b.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId).ok()?;
            Some(inv.Invoke().is_ok())
        })()
        .unwrap_or(false);
        CoUninitialize();
        log!("notificações: resposta pelo toast do Windows ({})", if r { "entregue" } else { "não deu" });
        r
    }
}
