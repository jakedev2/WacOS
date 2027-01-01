//! Base comum dos apps do WacOS em Rust: porte de src\comum (app2d.h, idioma.h, semaforo.h, simbolos.h,
//! fonte_cjk.h, barra_mac.h, ampliacao.h, leopard.h, pressao.h, nomes.h, abrircom.h, ajustes_arquivo.h) e uma
//! versão do menu de contexto (src\menu).
//!
//! Estado global: o C++ usa centenas de `g_*`. Aqui cada app guarda o seu estado num `Global<T>` (uma célula
//! sem trava, como a variável global do C++). Só a thread da interface mexe nele; não é "Rust idiomático", é a
//! tradução direta que permite portar arquivo por arquivo sem reescrever a lógica.

pub use windows;

pub mod abrircom;
pub mod ado;
pub mod edicao;
pub mod elastico;
pub mod versao;
pub mod associacoes; // os apps do WacOS em "Abrir com" e em Aplicativos padrão do Windows
pub mod ajustes;
pub mod ampliacao;
pub mod barravideo;
pub mod bitlocker;
pub mod btaudio;
pub mod campo;
pub mod cantos_dwm; // raio dos cantos do DWM pelo WacOSCantos.exe (apps/cantos)
pub mod app2d;
pub mod barramac;
pub mod cfmt;
pub mod cidades;
pub mod cjk;
pub mod compartilhar; // a janela de Compartilhar do Windows (issue #1101)
pub mod ctxmenu;
pub mod cursor;
pub mod dica; // a dica dos controles dos apps, mostrada pelo Shell (a do rust-glass em vidro)
pub mod modernos; // comandos do menu moderno do Windows 11 (issue #559)
pub mod liquido; // as interações e os materiais do rust-glass (molas, lente, toque, surgir)
pub mod liquido_gpu; // o vidro do rust-glass pela GPU (glass.wgsl em HLSL)
/// atalho: a mola do rust-glass de 0 a 1 (`liquido::mola_de_0_a_1`)
pub fn liquido_mola(t: f32, response: f32, damping: f32) -> f32 {
    liquido::mola_de_0_a_1(t, response, damping)
}
pub mod movimento; // molas analíticas (duracao/bounce) no modelo do liquid-rust / SwiftUI
pub mod gpu;
pub mod icones_online;
pub mod kit; // botão, interruptor, caixa, progresso e segmentos que todos os apps usam
pub mod idioma;
pub mod impressao; // a folha Imprimir do Mac: impressoras, escolhas e o DC (sem o PrintDlgEx do Windows)
pub mod leopard;
pub mod lixeira;
pub mod nomes;
pub mod palavras; // atalhos de palavra-chave do Spotlight
pub mod atalhos_proprios; // atalhos próprios de Ajustes > Teclado (opcional)
pub mod novoarq; // Novo Arquivo (issue #454)
pub mod pressao;
pub mod rede;
pub mod semaforo;
pub mod simbolo;
pub mod simbolo_vetor; // o desenho próprio de cada símbolo (sem a SF Pro no PC)
pub mod sf_simbolos; // SF Symbols da SF-Pro.ttf que o usuário baixou da Apple (com os .svg de reserva)
pub mod siri;
pub mod whisper;
pub mod squircle;
pub mod substituicoes; // a lista das Substituições de Texto
pub mod tahoe;
pub mod telas_windows; // os valores do HKCU que escondem telas do Windows (Shell, alternar e desinstalar)
pub mod tema;
pub mod temperatura;
pub mod tempodetela;
pub mod touch_keyboard;
pub mod unidades; // a tabela do Converter, também usada pelo Spotlight
pub mod url_busca; // URLs que o Shell aceita buscar (fontes da Ilha)
pub mod util;
pub mod vidro;
pub mod weather_sky;

pub use cfmt::Arg;
pub use idioma::{tr, tr_pick};
pub use util::*;

use std::cell::UnsafeCell;

/// Variável global da thread da interface (o `g_algo` do C++). Ver o comentário do módulo.
pub struct Global<T>(UnsafeCell<T>);
unsafe impl<T> Sync for Global<T> {}
impl<T> Global<T> {
    pub const fn new(v: T) -> Self {
        Global(UnsafeCell::new(v))
    }
    #[allow(clippy::mut_from_ref)]
    #[inline]
    pub fn get(&self) -> &mut T {
        unsafe { &mut *self.0.get() }
    }
}

/// `swprintf(buf, Tr(L"%d itens"), n)` -> `cf!(tr("%d itens"), n)`
#[macro_export]
macro_rules! cf {
    ($f:expr $(, $a:expr)* $(,)?) => {
        $crate::cfmt::format(&$f, &[$($crate::cfmt::Arg::from($a)),*])
    };
}
