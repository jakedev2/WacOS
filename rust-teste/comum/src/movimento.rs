//! Molas analíticas com a parametrização da Apple (`duracao` / `bounce`), no modelo do SwiftUI
//! `spring(duration:bounce:)`. A biblioteca `liquid-rust` (https://github.com/al1h3n/liquid-rust,
//! MIT/Apache-2.0, `motion.rs`) usa estas mesmas fórmulas para as animações do Liquid Glass do
//! Tahoe; aqui elas ficam disponíveis para qualquer app/parte do WacOS sem dependências novas.
//!
//! As molas são resolvidas em forma fechada: qualquer delta de quadro (60 Hz, 120 Hz, um quadro
//! perdido) cai na mesma curva, e reapontar no meio do voo mantém a velocidade — animações
//! interrompíveis de verdade. Para o app, `Animado::step(dt)` avança e devolve `true` enquanto a
//! mola ainda está se mexendo (continue pedindo quadros só enquanto devolver `true`).

use std::f32::consts::TAU;

/// Tempo e quique de uma mola: `duracao` é o tempo percebido de acomodação em segundos e `bounce`
/// é 0 para não passar do alvo, positivo para passar e voltar, negativo para uma curva mais seca.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mola {
    pub duracao: f32,
    pub bounce: f32,
}

impl Mola {
    /// SwiftUI `.smooth`: sem passar do alvo.
    pub const SMOOTH: Self = Self::new(0.5, 0.0);
    /// SwiftUI `.snappy`: pequena passada, usada em layout e morphs.
    pub const SNAPPY: Self = Self::new(0.5, 0.15);
    /// SwiftUI `.bouncy`: passada visível, usada depois de soltar.
    pub const BOUNCY: Self = Self::new(0.5, 0.3);
    /// SwiftUI `.interactiveSpring`: acompanha o dedo de perto.
    pub const INTERACTIVE: Self = Self::new(0.15, 0.14);
    /// Superfície abrindo (menu, popover, folha saindo do botão): sai na velocidade máxima e
    /// desacelera exponencialmente, sem overshoot (medido no iOS 27). Usar com `lancar_para(.., 1.0)`.
    pub const EMERGE: Self = Self::new(0.45, 0.0);
    /// Superfície fechando de volta no botão: a mesma curva, mais rápida. Fechar nunca quica.
    pub const RECEDE: Self = Self::new(0.3, 0.0);
    /// Botão de slider/interruptor assentando depois que o dedo solta (~0,1 s, sem tremor).
    pub const KNOB_SETTLE: Self = Self::new(0.18, 0.0);

    pub const fn new(duracao: f32, bounce: f32) -> Self {
        Self { duracao, bounce }
    }

    /// Versão criticamente amortecida, para "Reduzir movimento".
    pub fn sem_bounce(self) -> Self {
        Self::new(self.duracao * 0.8, self.bounce.min(0.0))
    }

    /// Frequência natural ω0 = 2π / duracao, em rad/s.
    pub fn frequencia(self) -> f32 {
        TAU / self.duracao.max(1e-3)
    }

    fn amortecimento(self) -> f32 {
        // Em bounce 1 a mola nunca para e o app pediria quadros para sempre; em -1 a razão vai ao
        // infinito. Limitar mantém a mola sempre convergindo.
        let bounce = self.bounce.clamp(-0.95, 0.95);
        if bounce >= 0.0 {
            1.0 - bounce
        } else {
            1.0 / (1.0 + bounce)
        }
    }

    /// Avança o deslocamento `x0` e a velocidade `v0` por `t` segundos: devolve (deslocamento, velocidade).
    pub fn solve(self, x0: f32, v0: f32, t: f32) -> (f32, f32) {
        let w0 = self.frequencia();
        let zeta = self.amortecimento();
        if zeta < 1.0 {
            let a = zeta * w0;
            let wd = w0 * (1.0 - zeta * zeta).sqrt();
            let (s, c) = (wd * t).sin_cos();
            let e = (-a * t).exp();
            let b = (v0 + a * x0) / wd;
            (e * (x0 * c + b * s), e * (v0 * c - (x0 * wd + a * b) * s))
        } else if zeta == 1.0 {
            let e = (-w0 * t).exp();
            let b = v0 + w0 * x0;
            (e * (x0 + b * t), e * (v0 - w0 * b * t))
        } else {
            let q = (zeta * zeta - 1.0).sqrt();
            let (r1, r2) = (-w0 * (zeta - q), -w0 * (zeta + q));
            let c2 = (v0 - r1 * x0) / (r2 - r1);
            let c1 = x0 - c2;
            let (e1, e2) = ((r1 * t).exp(), (r2 * t).exp());
            (c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
        }
    }
}

/// Um valor escalar guiado por uma [`Mola`] até um alvo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Animado {
    pub valor: f32,
    pub velocidade: f32,
    pub alvo: f32,
    pub mola: Mola,
}

const REPOUSO_EPSILON: f32 = 1e-3;
/// Longe do zero um `f32` não consegue ficar a menos de [`REPOUSO_EPSILON`] do alvo e para alguns
/// passos de float antes. Uma mola cujo balanço restante cabe nessa quantidade de passos já não
/// tem nada que o valor consiga mostrar.
const REPOUSO_PASSOS: f32 = 16.0;

impl Animado {
    /// Um valor em repouso.
    pub const fn new(valor: f32, mola: Mola) -> Self {
        Self { valor, velocidade: 0.0, alvo: valor, mola }
    }

    /// Reaponta mantendo valor e velocidade atuais (animação interrompível).
    pub fn animar_para(&mut self, alvo: f32, mola: Mola) {
        self.alvo = alvo;
        self.mola = mola;
    }

    /// Reaponta e *lança*: o valor sai na direção do alvo a `lancamento × ω0 × distância` em vez
    /// de acelerar do repouso. Com lançamento 1 numa mola sem bounce o deslocamento decai como um
    /// exponencial puro `e^(−ω0·t)`: velocidade total no primeiro quadro e pouso macio (é assim
    /// que o iOS 27 abre e fecha superfícies — [`Mola::EMERGE`], [`Mola::RECEDE`]). Uma mola
    /// partindo do repouso passa os primeiros 50 ms quase parada, o que parece atraso.
    pub fn lancar_para(&mut self, alvo: f32, mola: Mola, lancamento: f32) {
        let velocidade = (alvo - self.valor) * mola.frequencia() * lancamento.max(0.0);
        let mais_rapido = self.velocidade * velocidade > 0.0 && self.velocidade.abs() > velocidade.abs();
        if !mais_rapido {
            self.velocidade = velocidade;
        }
        self.animar_para(alvo, mola);
    }

    /// Salta para `valor` sem animação.
    pub fn snap(&mut self, valor: f32) {
        *self = Self::new(valor, self.mola);
    }

    /// Avança `dt` segundos. Devolve `true` enquanto ainda está se movendo.
    pub fn step(&mut self, dt: f32) -> bool {
        let dt = dt * crate::liquido::velocidade(); // Ajustes > "Velocidade das animações"
        if self.em_repouso() {
            self.valor = self.alvo;
            self.velocidade = 0.0;
            return false;
        }
        let (x, v) = self.mola.solve(self.valor - self.alvo, self.velocidade, dt);
        if !(x.is_finite() && v.is_finite()) {
            // Um alvo, passo ou mola NaN/infinito pousa na hora; deixado sozinho nunca ficaria em repouso.
            if !self.alvo.is_finite() {
                self.alvo = if self.valor.is_finite() { self.valor } else { 0.0 };
            }
            self.valor = self.alvo;
            self.velocidade = 0.0;
            return false;
        }
        let valor = self.alvo + x;
        if dt > 0.0 && valor == self.valor && x.abs() <= self.distancia_travada(dt) {
            // O passo arredondou de volta para o mesmo valor, perto do alvo: a mola travou ali de
            // vez, então pousa em vez de dizer que se mexe para sempre.
            self.valor = self.alvo;
            self.velocidade = 0.0;
            return false;
        }
        self.valor = valor;
        self.velocidade = v;
        true
    }

    /// `true` quando o valor está no alvo com velocidade desprezível, ou tão perto quanto um `f32`
    /// permite (dentro de 16 passos de float, em valores grandes).
    pub fn em_repouso(&self) -> bool {
        let desvio = self.valor - self.alvo;
        if desvio.abs() < REPOUSO_EPSILON && self.velocidade.abs() < REPOUSO_EPSILON {
            return true;
        }
        let limite = REPOUSO_PASSOS * self.passo_float();
        desvio.abs() <= limite && desvio.hypot(self.velocidade / self.mola.frequencia()) <= limite
    }

    /// Distância entre o alvo e o próximo `f32` maior: o menor movimento que o valor consegue fazer.
    fn passo_float(&self) -> f32 {
        self.alvo.abs().next_up() - self.alvo.abs()
    }

    /// Desvio dentro do qual um passo de `dt` não consegue mover o valor: segurar em `x`, uma mola
    /// rasteja até o alvo a cerca de `w0·x / 2ζ`; quando isso cobre menos de meio passo de float
    /// por quadro, todo passo arredonda de volta para o mesmo valor. Passos abaixo de 1 ms contam
    /// como 1 ms para uma rajada de passos minúsculos não pousar a mola cedo demais.
    fn distancia_travada(&self, dt: f32) -> f32 {
        let rastejo_por_desvio = self.mola.frequencia() / (2.0 * self.mola.amortecimento());
        self.passo_float() / (rastejo_por_desvio * dt.max(1e-3))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assentar(mola: Mola, passos: usize, dt: f32) -> Animado {
        let mut a = Animado::new(0.0, mola);
        a.animar_para(1.0, mola);
        for _ in 0..passos {
            a.step(dt);
        }
        a
    }

    #[test]
    fn mola_independe_da_taxa_de_quadros() {
        let a60 = assentar(Mola::BOUNCY, 18, 1.0 / 60.0).valor;
        let a120 = assentar(Mola::BOUNCY, 36, 1.0 / 120.0).valor;
        assert!((a60 - a120).abs() < 1e-4, "{a60} vs {a120}");
    }

    #[test]
    fn mola_bouncy_passa_do_alvo() {
        let mut a = Animado::new(0.0, Mola::BOUNCY);
        a.animar_para(1.0, Mola::BOUNCY);
        let pico = (0..120).map(|_| (a.step(1.0 / 120.0), a.valor).1).fold(0.0, f32::max);
        assert!(pico > 1.02, "pico {pico}");
    }

    #[test]
    fn mola_smooth_nunca_passa_do_alvo() {
        let mut a = Animado::new(0.0, Mola::SMOOTH);
        a.animar_para(1.0, Mola::SMOOTH);
        let pico = (0..240).map(|_| (a.step(1.0 / 120.0), a.valor).1).fold(0.0, f32::max);
        assert!(pico <= 1.0 + 1e-4, "pico {pico}");
    }

    #[test]
    fn mola_assenta_em_duas_duracoes() {
        assert!(assentar(Mola::SNAPPY, 120, 1.0 / 120.0).em_repouso());
    }

    #[test]
    fn lancamento_emerge_e_exponencial_puro() {
        let mut a = Animado::new(0.0, Mola::EMERGE);
        a.lancar_para(1.0, Mola::EMERGE, 1.0);
        let w0 = Mola::EMERGE.frequencia();
        for quadro in 1..=30 {
            a.step(1.0 / 120.0);
            let esperado = 1.0 - (-w0 * quadro as f32 / 120.0).exp();
            assert!((a.valor - esperado).abs() < 1e-4, "quadro {quadro}: {} vs {esperado}", a.valor);
        }
    }

    #[test]
    fn valores_grandes_e_extremos_assentam() {
        for mola in [Mola::new(0.05, 0.95), Mola::new(2.0, -0.95), Mola::new(1.0, 0.5)] {
            let mut a = Animado::new(0.0, mola);
            a.animar_para(1e5, mola);
            let mut passos = 0;
            while a.step(1.0 / 60.0) && passos < 200_000 {
                passos += 1;
            }
            assert!(passos < 200_000, "{mola:?} travou em {}", a.valor);
            assert_eq!(a.valor, 1e5);
        }
    }
}
