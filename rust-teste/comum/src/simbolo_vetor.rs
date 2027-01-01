//! Os símbolos desenhados pelo próprio WacOS: a reserva de cada SF Symbol quando a SF Pro da Apple não está no PC.
//! Desenho próprio, numa grade de 24 × 24 (y para baixo), com as proporções dos símbolos do macOS mas sem copiar
//! os caminhos da Apple. Cada símbolo é uma linha curta de comandos; cada comando vira uma geometria do Direct2D e
//! elas se juntam (ou recortam) numa só, guardada em cache.
//!
//! Comandos, separados por ";" (números em unidades da grade; ângulos em graus, 0 = direita, positivo = horário):
//!   c x y r            círculo cheio              o x y r t          anel (traço t)
//!   e x y rx ry        elipse cheia               r x y w h k        retângulo cheio de canto k
//!   R x y w h k t      contorno de retângulo      l x1 y1 x2 y2 t    linha de ponta redonda
//!   p t x1 y1 x2 y2 …  linha quebrada aberta      q t x1 y1 …        contorno fechado
//!   f x1 y1 x2 y2 …    polígono cheio (cantos levemente arredondados)
//!   B x0 y0 c1x c1y c2x c2y x y …  curva Bézier cúbica fechada e cheia
//!   a x y r a0 a1 t    arco com traço             A x y r a0 a1      fatia cheia
//!   g x y tam peso it c  o caractere `c` da Segoe UI (peso 400/700, it = 1 itálico), com a base em y
//!   "-" antes do comando recorta em vez de somar; "s" passa para a camada secundária (mais apagada)

use std::collections::HashMap;

use windows::core::Interface;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;

use crate::{mat, pt, Global, RectF};

/// (nome, desenho). Os nomes são os do macOS; os desenhos, nossos.
const TABELA: &[(&str, &str)] = &[
    ("accessibility", "o 12 12 10 1.8;c 12 7 1.7;p 1.8 7 9.5 12 10.5 17 9.5;l 12 10.5 12 14 2;p 1.8 9.5 18.5 12 14 14.5 18.5"),
    ("airplay.audio", "a 12 10.5 9.2 130 410 1.8;a 12 10.5 6 130 410 1.8;a 12 10.5 2.8 130 410 1.8;f 12 13.5 17.5 20.5 6.5 20.5"),
    ("airpods.gen3", "e 7.5 7 3.6 4.2;r 3.6 8 2.6 12.5 1.3;-e 8.3 6.5 1.3 1.6;e 16.5 7 3.6 4.2;r 17.8 8 2.6 12.5 1.3;-e 15.7 6.5 1.3 1.6"),
    ("antenna.radiowaves.left.and.right", "c 12 9 1.8;l 12 11 12 21 2;a 12 9 5 145 215 1.8;a 12 9 5 -35 35 1.8;a 12 9 9 145 215 1.8;a 12 9 9 -35 35 1.8"),
    ("apple.intelligence", "a 12 12 9 0 360 1.7;e 12 7.2 3.2 4.8;-e 12 7.2 1.8 3.4;e 12 16.8 3.2 4.8;-e 12 16.8 1.8 3.4;e 7.2 12 4.8 3.2;-e 7.2 12 3.4 1.8;e 16.8 12 4.8 3.2;-e 16.8 12 3.4 1.8"),
    ("apple.logo", "B 12 7.65 13.3 7.65 14.45 6.2 16.4 6.2 18.25 6.2 19.65 7.1 20.45 8.35 18.55 9.45 17.4 10.65 17.4 12.35 17.4 14.1 18.65 15.35 20.9 15.85 20.3 17.85 19.25 19.75 18.1 21.15 17.15 22.3 16.15 22.9 15.05 22.9 13.85 22.9 13.15 22.1 12 22.1 10.85 22.1 10.15 22.9 8.95 22.9 7.85 22.9 6.8 22.25 5.85 21.05 4.15 18.85 3.1 15.7 3.1 12.6 3.1 8.95 5.2 6.2 7.65 6.2 9.55 6.2 10.7 7.65 12 7.65;B 11.85 6.2 14.35 6.35 16.15 4.1 15.95 1.15 13.55 1.3 11.65 3.65 11.85 6.2"),
    ("arrow.counterclockwise", "a 12 13 8 -60 210 2;f 2.2 9 9 11.5 4.2 5.2"),
    ("arrow.down.circle.fill", "c 12 12 10;-l 12 6.5 12 16 2;-p 2 7.5 12 12 16.5 16.5 12"),
    ("arrow.uturn.backward", "p 2 4 9 15 9 16.5 9 20 12.5 20 15.5 16.5 19 9 19;p 2 8 5 4 9 8 13"),
    ("at", "g 1 19 21 400 0 @"),
    ("backward.fill", "f 12 6 12 18 2 12;f 22 6 22 18 12 12"),
    ("battery.0percent", "R 1.5 7 19 10 3 1.6;r 21.5 10 1.5 4 0.7"),
    ("battery.100percent", "R 1.5 7 19 10 3 1.6;r 3.5 9 15 6 1.5;r 21.5 10 1.5 4 0.7"),
    ("battery.100percent.bolt", "R 1.5 7 19 10 3 1.6;r 3.5 9 15 6 1.5;r 21.5 10 1.5 4 0.7;-f 12.5 6 8 12.5 11 12.5 9.5 18 14.5 11.5 11.5 11.5"),
    ("battery.25percent", "R 1.5 7 19 10 3 1.6;r 3.5 9 4 6 1.5;r 21.5 10 1.5 4 0.7"),
    ("battery.50percent", "R 1.5 7 19 10 3 1.6;r 3.5 9 7.5 6 1.5;r 21.5 10 1.5 4 0.7"),
    ("battery.75percent", "R 1.5 7 19 10 3 1.6;r 3.5 9 11 6 1.5;r 21.5 10 1.5 4 0.7"),
    ("bell.badge.fill", "f 5 17 5.5 10 7.5 6 12 4.5 16.5 6 18.5 10 19 17;r 3.5 16 17 2.5 1.2;c 12 20 2;c 19 5 3.5"),
    ("bold", "g 4.5 20 21 700 0 B"),
    ("bolt.fill", "f 14 2 5 13.5 11 13.5 9.5 22 19 10 13 10"),
    ("briefcase.fill", "r 2 7 20 13 2.5;R 8.5 3.5 7 4.5 1.5 1.8"),
    ("cable.connector", "r 8.5 3 7 9 1.5;l 10.5 1 10.5 3 1.5;l 13.5 1 13.5 3 1.5;r 10.8 12 2.4 4 0.5;l 12 16 12 23 1.8"),
    ("calendar", "R 2.5 3.5 19 17.5 3 1.8;r 3 3.5 18 5 2;c 7 12 1.1;c 12 12 1.1;c 17 12 1.1;c 7 16.5 1.1;c 12 16.5 1.1"),
    ("calendar.badge.clock", "R 2 3.5 16 15 3 1.8;r 2.5 3.5 15 4.5 2;c 6 11 1;c 10 11 1;c 6 15 1;-c 18 18 6.5;o 18 18 5 1.6;p 1.6 18 15 18 18 20 19.5"),
    ("camera.fill", "r 2 7 20 13.5 3;r 8 4.5 8 4 1.5;-c 12 13.5 4.6;c 12 13.5 3.2"),
    ("camera.filters", "o 12 8.5 5.5 1.6;o 8.5 14.5 5.5 1.6;o 15.5 14.5 5.5 1.6"),
    ("camera.macro", "f 12 3 15.5 9 12 15 8.5 9;f 3.5 9 12 15 12 21 5 17;f 20.5 9 12 15 12 21 19 17"),
    ("captions.bubble.fill", "r 2 3.5 20 14 3.5;f 6 16 6 21.5 11.5 16;-l 6 9.5 10 9.5 1.6;-l 12.5 9.5 18 9.5 1.6;-l 6 13 13 13 1.6;-l 15.5 13 18 13 1.6"),
    ("chart.bar.fill", "r 3 13 4.5 8 1.2;r 9.75 8 4.5 13 1.2;r 16.5 3 4.5 18 1.2"),
    ("checklist", "p 1.8 2.5 6 4.5 8 8 4;p 1.8 2.5 14 4.5 16 8 12;l 11 6 21.5 6 1.8;l 11 14 21.5 14 1.8;l 11 19.5 21.5 19.5 1.8"),
    ("checkmark", "p 2.2 4 12.5 9.5 18.5 20 5"),
    ("chevron.compact.up", "p 2.2 3 14.5 12 9.5 21 14.5"),
    ("chevron.down", "p 2.2 5 8.5 12 15.5 19 8.5"),
    ("chevron.left", "p 2.2 15.5 5 8.5 12 15.5 19"),
    ("chevron.right", "p 2.2 8.5 5 15.5 12 8.5 19"),
    ("circle.lefthalf.filled", "o 12 12 9.2 1.8;A 12 12 9.3 90 270"),
    ("clock.arrow.trianglehead.counterclockwise.rotate.90", "a 12.5 12 8.5 -70 230 1.8;f 2 8.5 7.5 10 4.5 4.5;p 1.8 12.5 7.5 12.5 12 15.5 14"),
    ("computermouse.fill", "r 6 2.5 12 19 6;-l 12 5 12 9 1.5"),
    ("cursorarrow.rays", "f 10 9 10 21 13 18 15.5 22.5 17.5 21.5 15 17 19 17;l 10 2 10 5 1.6;l 3 9 6 9 1.6;l 5 4 7 6 1.6;l 15 4 13 6 1.6;l 5 14 7 12 1.6"),
    ("desktopcomputer", "R 1.5 3 21 14 2.5 1.8;r 2 13.5 20 3.5 1.5;r 9.5 17 5 3 0.5;r 7 19.5 10 1.6 0.8"),
    ("display", "R 1.5 3 21 14 2.5 1.8;r 9.5 17 5 3 0.5;r 7 19.5 10 1.6 0.8"),
    ("dock.rectangle", "R 1.5 3.5 21 17 3 1.8;r 5 15 14 3 1.2"),
    ("dot.radiowaves.left.and.right", "c 12 12 2;a 12 12 5.5 140 220 1.8;a 12 12 5.5 -40 40 1.8;a 12 12 9.5 140 220 1.8;a 12 12 9.5 -40 40 1.8"),
    ("ellipsis.circle", "o 12 12 9.5 1.8;c 7.5 12 1.3;c 12 12 1.3;c 16.5 12 1.3"),
    // o Ethernet da barra do macOS 27 (‹···›): símbolo do sistema, fora dos SF Symbols públicos
    ("ethernet", "p 1.8 6 7.5 2 12 6 16.5;p 1.8 18 7.5 22 12 18 16.5;c 8.8 12 1.25;c 12 12 1.25;c 15.2 12 1.25"),
    ("envelope.fill", "r 1.5 4.5 21 15 3;-p 1.6 2.5 6 12 13 21.5 6"),
    ("externaldrive.fill", "r 1.5 7.5 21 11 3;-c 18 13 1.2"),
    ("faceid", "p 1.8 3 8 3 5 5 3 8 3;p 1.8 16 3 19 3 21 5 21 8;p 1.8 3 16 3 19 5 21 8 21;p 1.8 21 16 21 19 19 21 16 21;l 8.5 9 8.5 11 1.8;l 15.5 9 15.5 11 1.8;p 1.6 12 9 12 13.5 11 13.5;a 12 12 4.5 40 140 1.6"),
    ("folder", "q 1.8 2.5 18.5 2.5 5.5 3.5 4.5 9 4.5 11 6.5 20.5 6.5 21.5 7.5 21.5 18.5 20.5 19.5 3.5 19.5;l 2.5 9.5 21.5 9.5 1.6"),
    ("folder.fill", "f 2 7 2 5 3 4 9.2 4 11.2 6 21 6 22 7 22 19 21 20 3 20 2 19;-l 2 9.5 22 9.5 0.8"),
    ("folder.badge.plus", "q 1.8 2.5 18.5 2.5 5.5 3.5 4.5 9 4.5 11 6.5 20.5 6.5 21.5 7.5 21.5 18.5 20.5 19.5 3.5 19.5;l 2.5 9.5 21.5 9.5 1.6;-c 19 7 6;c 19 7 4.6;-l 19 4.6 19 9.4 1.6;-l 16.6 7 21.4 7 1.6"),
    ("forward.fill", "f 2 6 2 18 12 12;f 12 6 12 18 22 12"),
    ("gamecontroller.fill", "f 7 5 17 5 21 9 23 18 21 21 17.5 19.5 15 16 9 16 6.5 19.5 3 21 1 18 3 9;-l 7.5 9 7.5 13 1.6;-l 5.5 11 9.5 11 1.6;-c 16 9.5 1.1;-c 18 12 1.1"),
    ("gear.badge", "q 1.7 8.38 7.35 8.86 5.06 12.14 5.06 12.62 7.35 13.35 7.66 15.31 6.37 17.63 8.69 16.34 10.65 16.65 11.38 18.94 11.86 18.94 15.14 16.65 15.62 16.34 16.35 17.63 18.31 15.31 20.63 13.35 19.34 12.62 19.65 12.14 21.94 8.86 21.94 8.38 19.65 7.65 19.34 5.69 20.63 3.37 18.31 4.66 16.35 4.35 15.62 2.06 15.14 2.06 11.86 4.35 11.38 4.66 10.65 3.37 8.69 5.69 6.37 7.65 7.66;o 10.5 13.5 2.5 1.6;-c 19 5 5.2;c 19 5 3.6"),
    ("gearshape.fill", "c 12 12 8;l 12 2.5 12 21.5 3.6;l 2.5 12 21.5 12 3.6;l 5.3 5.3 18.7 18.7 3.6;l 18.7 5.3 5.3 18.7 3.6;-c 12 12 3.2"),
    ("globe", "o 12 12 9.5 1.6;e 12 12 4.5 9.5;-e 12 12 3 8;l 2.5 12 21.5 12 1.6;l 4.5 7 19.5 7 1.4;l 4.5 17 19.5 17 1.4"),
    ("hand.raised.fill", "r 5 4 3 11 1.5;r 8.3 2 3 12 1.5;r 11.6 3 3 11 1.5;r 14.9 5 3 10 1.5;f 5 12 18 12 18 17 14.5 22 8.5 22 4 16 2.5 12 3.5 11 5 12"),
    ("headphones", "a 12 13 8.5 180 360 2;r 2.5 13 5 8 2;r 16.5 13 5 8 2"),
    ("hourglass", "l 5 3 19 3 1.8;l 5 21 19 21 1.8;p 1.8 6.5 3 6.5 6 12 12 17.5 6 17.5 3;p 1.8 6.5 21 6.5 18 12 12 17.5 18 17.5 21"),
    ("icloud", "q 1.8 6.5 19 3 18 2.5 14.5 4.5 12 6.5 11.5 7 8 10 5.5 14 6 16.5 9.5 19.5 10.5 21.5 13.5 21 17 18.5 19"),
    ("icloud.fill", "c 7 14.5 4.5;c 12 10.5 6;c 17.5 14.5 4.5;r 6 13 12 6.5 1"),
    ("info.circle.fill", "c 12 12 10;-c 12 7.5 1.4;-l 12 11 12 17.5 2.2;-l 10 11 12 11 1.6;-l 9.5 17.5 14.5 17.5 1.6"),
    ("internaldrive.fill", "r 1.5 7.5 21 11 3;-c 18 13 1.2;-l 4.5 13 10 13 1.4"),
    ("italic", "l 10 3 18 3 1.9;l 6 21 14 21 1.9;l 14 3 10 21 2.1"),
    ("keyboard", "R 1.5 5 21 14 2.5 1.6;c 5.5 9 0.9;c 9 9 0.9;c 12.5 9 0.9;c 16 9 0.9;c 19 9 0.9;c 5.5 12 0.9;c 9 12 0.9;c 12.5 12 0.9;c 16 12 0.9;c 19 12 0.9;l 7.5 15.5 16.5 15.5 1.6"),
    ("keyboard.fill", "r 1.5 5 21 14 2.5;-c 5.5 9 0.9;-c 9 9 0.9;-c 12.5 9 0.9;-c 16 9 0.9;-c 19 9 0.9;-c 5.5 12 0.9;-c 9 12 0.9;-c 12.5 12 0.9;-c 16 12 0.9;-c 19 12 0.9;-l 7.5 15.5 16.5 15.5 1.6"),
    ("link", "R 2 9 11 6 3 1.8;R 11 9 11 6 3 1.8"),
    ("list.bullet", "c 4 6 1.4;c 4 12 1.4;c 4 18 1.4;l 8.5 6 21 6 1.8;l 8.5 12 21 12 1.8;l 8.5 18 21 18 1.8"),
    ("list.bullet.rectangle", "R 1.5 3 21 18 3 1.6;c 6 8.5 1;c 6 12 1;c 6 15.5 1;l 9 8.5 18 8.5 1.6;l 9 12 18 12 1.6;l 9 15.5 18 15.5 1.6"),
    ("list.dash", "l 3 6 5.5 6 1.8;l 3 12 5.5 12 1.8;l 3 18 5.5 18 1.8;l 8.5 6 21 6 1.8;l 8.5 12 21 12 1.8;l 8.5 18 21 18 1.8"),
    ("list.number", "g 2 8 7 700 0 1;g 2 14 7 700 0 2;g 2 20 7 700 0 3;l 8.5 6 21 6 1.8;l 8.5 12 21 12 1.8;l 8.5 18 21 18 1.8"),
    ("location.circle.fill", "c 12 12 10;-f 17 7 7 11 11 13 13 17"),
    ("location.fill", "f 21 3 3 11 11 13 13 21"),
    ("lock", "R 4.5 10 15 11 2.5 1.8;a 12 7.5 4.2 180 360 1.8;l 7.8 7.5 7.8 10 1.8;l 16.2 7.5 16.2 10 1.8"),
    ("lock.fill", "r 4.5 10 15 11 2.5;a 12 7.5 4.2 180 360 2;l 7.8 7.5 7.8 10.5 2;l 16.2 7.5 16.2 10.5 2"),
    ("lock.open", "R 3 10 13 11 2.5 1.8;a 17.5 7 3.8 180 360 1.8;l 13.7 7 13.7 10 1.8"),
    ("lock.rectangle.fill", "r 1.5 4 21 16 3;-r 8.5 11.5 7 5 1;-a 12 10.5 2.2 180 360 1.4;-l 9.8 10.5 9.8 12 1.4;-l 14.2 10.5 14.2 12 1.4"),
    ("lock.shield.fill", "f 12 2 20 5 20 12 12 22 4 12 4 5;-r 8.8 11 6.4 5 1;-a 12 10 2 180 360 1.4;-l 10 10 10 11.5 1.4;-l 14 10 14 11.5 1.4"),
    ("macwindow.on.rectangle", "R 1.5 6.5 16 13 2.5 1.6;l 1.5 10 17.5 10 1.4;p 1.6 6 4 6 3.5 7.5 2 21 2 22.5 3.5 22.5 14.5 21 16"),
    ("magnifyingglass", "o 10 10 6.8 2;l 15 15 21 21 2.6"),
    ("megaphone.fill", "f 3 9 9 9 19 3.5 19 20.5 9 15 3 15;r 6 15 3.5 5.5 1.2"),
    ("menubar.dock.rectangle", "R 1.5 3.5 21 17 3 1.8;r 2 4 20 3 1.5;r 5 15 14 3 1.2"),
    ("microphone.fill", "r 8.5 2 7 12.5 3.5;a 12 9.5 6.5 0 180 1.8;l 12 16 12 21 1.8"),
    ("moon.fill", "c 12 12 9.5;-c 17.5 6.2 7.8"),
    ("music.note", "l 14.5 3 14.5 17 2;e 11 17.5 4 3.2;f 13.5 2.5 20 4.5 20 8.5 13.5 6.5"),
    ("network", "o 12 12 9.5 1.6;e 12 12 4 9.5;-e 12 12 2.6 8.2;l 2.5 12 21.5 12 1.4"),
    ("note.text", "R 2.5 3 19 18 3 1.6;l 6.5 8.5 17.5 8.5 1.6;l 6.5 12 17.5 12 1.6;l 6.5 15.5 13 15.5 1.6"),
    ("paperclip", "p 1.8 15.5 7.5 15.5 17.5 13.5 20.5 10.5 20.5 8.5 17.5 8.5 5.5 10 3.5 12 3.5 13 5.5 13 15 12 16 11 15 11 7.5"),
    ("pause.fill", "r 5 3.5 5 17 1.5;r 14 3.5 5 17 1.5"),
    ("pencil.tip.crop.circle", "o 12 12 9.5 1.6;p 1.6 9 15 12 6 15 15;l 9.6 13.5 14.4 13.5 1.6"),
    ("person.2", "o 9 8 3.5 1.6;a 9 21 7 200 340 1.6;o 16.5 8.5 3 1.5;a 17 20 5.5 225 330 1.5"),
    ("person.2.fill", "c 9 8 3.8;f 2 20 3 15 6 13 12 13 15 15 16 20;c 16.5 8.5 3.2;f 17 13.2 19.5 13.5 21.5 15.5 22 19.5 17.2 19.5 16.8 15.5"),
    ("person.badge.key.fill", "c 9 7.5 4;f 1.5 20 2.5 14.5 5.5 12.5 12.5 12.5 14.5 14 14.5 20;o 18.5 12.5 2.5 1.5;l 18.5 15 18.5 21.5 1.6;l 18.5 19 20.5 19 1.4"),
    ("person.crop.circle", "o 12 12 9.5 1.6;o 12 9.5 3.3 1.6;a 12 21 7 220 320 1.6"),
    ("person.crop.circle.fill", "c 12 12 10;-c 12 9.5 3.6;-f 5.5 18.5 7.5 15 10 14 14 14 16.5 15 18.5 18.5 15 20.5 9 20.5"),
    ("person.crop.circle.badge.plus", "o 11 12 9 1.6;o 11 9.5 3 1.6;a 11 20.5 6.5 220 320 1.6;-c 19 18 4.8;l 19 14.5 19 21.5 1.8;l 15.5 18 22.5 18 1.8"),
    ("person.fill", "c 12 7 4.5;f 3.5 21 4.5 16 8 13.5 16 13.5 19.5 16 20.5 21"),
    ("person.wave.2.fill", "c 12 7 3.8;f 5.5 21 6.5 15.5 9 13.5 15 13.5 17.5 15.5 18.5 21;a 12 9 8 155 205 1.6;a 12 9 8 -25 25 1.6;a 12 9 11.2 155 205 1.6;a 12 9 11.2 -25 25 1.6"),
    ("photo", "R 1.5 4 21 16 3 1.6;c 8 9 1.8;f 3 18.5 9 12.5 12.5 15.5 15.5 11.5 21 18.5"),
    ("photo.fill", "r 1.5 4 21 16 3;-c 8 9 1.8;-f 3 18.5 9 12.5 12.5 15.5 15.5 11.5 21 18.5"),
    ("photo.on.rectangle", "R 5.5 2.5 17 13.5 2.5 1.6;c 10.5 6.8 1.4;f 7.5 14 11.5 10 14 12.5 16.5 9.5 20.5 14;p 1.6 1.5 7 1.5 18.5 3.5 20.5 17.5 20.5"),
    ("photo.on.rectangle.angled", "R 5 3 16 12.5 2.5 1.6;c 10 7.5 1.3;f 7 13.5 11 9.5 13.5 12 16 9 19.5 13.5;s;p 1.6 2.5 8 1.8 17 3 19.5 15 21"),
    ("pin", "q 1.6 8 2.5 16 2.5 15 5 15 10 18 14 6 14 9 10 9 5;l 12 14 12 21.5 1.8"),
    ("pin.fill", "f 8 2.5 16 2.5 15 5 15 10 18 14 6 14 9 10 9 5;l 12 14 12 21.5 1.8"),
    ("play.fill", "f 5 3 5 21 20.5 12"),
    ("plus.circle", "o 12 12 9.5 1.8;l 12 7 12 17 1.8;l 7 12 17 12 1.8"),
    ("plus.magnifyingglass", "o 10 10 6.8 2;l 15 15 21 21 2.6;l 10 7 10 13 1.8;l 7 10 13 10 1.8"),
    ("printer.fill", "r 2 8 20 10 2.5;r 6 2.5 12 4.5 1;r 6.5 14 11 7.5 1;-l 8.5 17 15.5 17 1.2;-l 8.5 19.5 13 19.5 1.2;-c 18.5 11 1"),
    ("record.circle.fill", "c 12 12 10;-c 12 12 6.5;c 12 12 5"),
    ("rectangle.3.group", "R 1.5 3.5 9.5 7.5 2 1.6;R 13 3.5 9.5 7.5 2 1.6;R 1.5 13 21 7.5 2 1.6"),
    ("rectangle.and.hand.point.up.left.fill", "r 1.5 3 21 14 3;-f 12 9 12 22 15 19 17.5 23.5 21 23.5 18 17.5 22 17.5;f 12.8 10.5 12.8 20 15 18 17 22 19 22 17 17.5 19.5 17"),
    ("rectangle.on.rectangle", "R 1.5 2.5 16 13 2.5 1.6;-r 5.5 7 17.5 15 3;R 6.5 8 16 13 2.5 1.6"),
    ("rectangle.split.3x1.fill", "r 1.5 5 6 14 2;r 9 5 6 14 1;r 16.5 5 6 14 2"),
    ("shield.lefthalf.filled", "q 1.8 12 2.5 20 5.5 20 12 12 21.5 4 12 4 5.5;f 12 2.5 4 5.5 4 12 12 21.5"),
    ("sidebar.left", "R 1.5 3.5 21 17 3 1.8;l 9 3.5 9 20.5 1.8;l 4 8 6.5 8 1.4;l 4 11 6.5 11 1.4;l 4 14 6.5 14 1.4"),
    ("slider.horizontal.3", "l 2 6 22 6 1.6;l 2 12 22 12 1.6;l 2 18 22 18 1.6;c 15 6 2.6;c 8 12 2.6;c 16 18 2.6"),
    ("sparkles", "f 10 3 11.5 9 16.5 10.5 11.5 12 10 18 8.5 12 3.5 10.5 8.5 9;f 18.5 13 19.3 16 22.5 17 19.3 18 18.5 21 17.7 18 14.5 17 17.7 16;f 18 2 18.6 4 20.5 4.6 18.6 5.2 18 7.2 17.4 5.2 15.5 4.6 17.4 4"),
    ("speaker.fill", "r 2 8.5 4.5 7 1.3;f 6 8.5 12.5 3.5 13.5 4 13.5 20 12.5 20.5 6 15.5"),
    ("speaker.slash.fill", "r 2 8.5 4.5 7 1.3;f 6 8.5 12.5 3.5 13.5 4 13.5 20 12.5 20.5 6 15.5;-l 3 3 21 21 3.4;l 3 3 21 21 1.8"),
    ("speaker.wave.1.fill", "r 1 8.5 4 7 1.2;f 4.5 8.5 10 3.8 11 4.2 11 19.8 10 20.2 4.5 15.5;a 11.5 12 4 -48 48 1.8"),
    ("speaker.wave.2.fill", "r 1 8.5 4 7 1.2;f 4.5 8.5 10 3.8 11 4.2 11 19.8 10 20.2 4.5 15.5;a 11.5 12 4 -48 48 1.8;a 11.5 12 7.5 -48 48 1.8"),
    ("speaker.wave.3.fill", "r 0.5 8.5 3.5 7 1.1;f 3.5 8.5 8.5 3.8 9.5 4.2 9.5 19.8 8.5 20.2 3.5 15.5;a 10 12 3.6 -48 48 1.7;a 10 12 7 -48 48 1.7;a 10 12 10.4 -48 48 1.7"),
    ("speaker.wave.3", "q 1.6 1 8.5 4 8.5 9 4.2 9.8 4.6 9.8 19.4 9 19.8 4 15.5 1 15.5;a 10 12 3.6 -48 48 1.6;a 10 12 7 -48 48 1.6;a 10 12 10.4 -48 48 1.6"),
    ("square.and.arrow.up", "p 1.8 8 9 5 9 5 21.5 19 21.5 19 9 16 9;l 12 2.5 12 15 1.8;p 1.8 8 6.5 12 2.5 16 6.5"),
    ("square.and.arrow.up.fill", "r 4.5 8.5 15 13.5 2;l 12 2.5 12 15 2.2;-l 12 8 12 15 3.8;l 12 2.5 12 15 2;p 2 8 6.5 12 2.5 16 6.5"),
    ("square.and.pencil", "p 1.8 11 4 5 4 3.5 5.5 3.5 19 5 20.5 18.5 20.5 20 19 20 13;l 10 14 20.5 3.5 2;f 8.5 15.5 9.3 12.7 11.3 14.7"),
    ("square.grid.2x2", "R 2.5 2.5 8 8 2 1.6;R 13.5 2.5 8 8 2 1.6;R 2.5 13.5 8 8 2 1.6;R 13.5 13.5 8 8 2 1.6"),
    ("square.grid.2x2.fill", "r 2 2 9 9 2;r 13 2 9 9 2;r 2 13 9 9 2;r 13 13 9 9 2"),
    ("strikethrough", "g 4.5 18 19 400 0 S;l 2.5 12 21.5 12 1.6"),
    ("sun.max", "o 12 12 4.2 1.7;l 12 1.5 12 4 1.7;l 12 20 12 22.5 1.7;l 1.5 12 4 12 1.7;l 20 12 22.5 12 1.7;l 4.6 4.6 6.4 6.4 1.7;l 17.6 17.6 19.4 19.4 1.7;l 19.4 4.6 17.6 6.4 1.7;l 6.4 17.6 4.6 19.4 1.7"),
    ("sun.max.fill", "c 12 12 5;l 12 1.5 12 4 1.8;l 12 20 12 22.5 1.8;l 1.5 12 4 12 1.8;l 20 12 22.5 12 1.8;l 4.6 4.6 6.4 6.4 1.8;l 17.6 17.6 19.4 19.4 1.8;l 19.4 4.6 17.6 6.4 1.8;l 6.4 17.6 4.6 19.4 1.8"),
    ("sun.min", "o 12 12 4.2 1.7;c 12 3.5 1.1;c 12 20.5 1.1;c 3.5 12 1.1;c 20.5 12 1.1;c 6 6 1.1;c 18 18 1.1;c 18 6 1.1;c 6 18 1.1"),
    ("switch.2", "R 2 3 20 7.5 3.75 1.6;c 17.75 6.75 2.4;r 2 13.5 20 7.5 3.75;-c 6.25 17.25 2.4"),
    ("tablecells", "R 1.5 3.5 21 17 3 1.6;l 1.5 9 22.5 9 1.6;l 1.5 14.5 22.5 14.5 1.6;l 8.5 3.5 8.5 20.5 1.6;l 15.5 3.5 15.5 20.5 1.6"),
    ("textformat", "g 0.5 19 20 400 0 A;g 11.5 19 14 400 0 a"),
    ("textformat.size", "g 0.5 19 20 400 0 A;g 12.5 19 13 400 0 A"),
    ("timer", "o 12 13 9 1.8;l 12 1.5 12 4 1.8;l 9.5 1.5 14.5 1.5 1.8;s;A 12 13 7.2 -90 40"),
    ("touchid", "a 12 12 9.5 200 340 1.5;a 12 12 6.5 180 360 1.5;a 12 12 6.5 20 70 1.5;a 12 12 3.5 170 400 1.5;l 12 12 12 17 1.5;a 12 12 9.5 20 60 1.5;a 12 12 9.5 120 160 1.5"),
    ("trash", "l 3 5.5 21 5.5 1.8;R 9 2 6 3.5 1 1.6;q 1.8 5 5.5 6.2 20 7.5 21.5 16.5 21.5 17.8 20 19 5.5;l 9.5 9 9.8 18 1.5;l 14.5 9 14.2 18 1.5"),
    ("trash.slash", "l 3 5.5 21 5.5 1.8;R 9 2 6 3.5 1 1.6;q 1.8 5 5.5 6.2 20 7.5 21.5 16.5 21.5 17.8 20 19 5.5;-l 2 2 22 22 3.6;l 2 2 22 22 1.8"),
    ("underline", "p 1.9 6.5 3 6.5 11 9 15.5 12 16.5 15 15.5 17.5 11 17.5 3;l 5 21 19 21 1.8"),
    ("waveform", "l 2 10.5 2 13.5 1.8;l 5.5 7 5.5 17 1.8;l 9 3 9 21 1.8;l 12.5 8 12.5 16 1.8;l 16 5 16 19 1.8;l 19.5 9 19.5 15 1.8;l 23 11 23 13 1.8"),
    ("wifi", "a 12 19.5 14.5 -135 -45 2.6;a 12 19.5 9.2 -135 -45 2.6;A 12 20 4.6 -135 -45"),
    ("wifi.exclamationmark", "a 12 19.5 14.5 -135 -45 2.6;a 12 19.5 9.2 -135 -45 2.6;A 12 20 4.6 -135 -45;-r 17 11 7 13 1;l 20.5 13 20.5 18 2;c 20.5 21.5 1.2"),
    ("wifi.slash", "a 12 19.5 14.5 -135 -45 2.6;a 12 19.5 9.2 -135 -45 2.6;A 12 20 4.6 -135 -45;-l 3 2 21 22 3.6;l 3 2 21 22 1.8"),
    ("iphone", "R 6 1.5 12 21 3 1.7;r 10 3.2 4 1.3 0.65"),
    ("computermouse", "R 6 2.5 12 19 6 1.7;l 12 5 12 9 1.5"),
    ("thermometer.medium", "R 9.5 2 5 13 2.5 1.6;o 12 17.5 4 1.6;c 12 17.5 2.4;l 12 9 12 16 2"),
    ("x.squareroot", "p 1.8 1.5 13 4 12 7.5 21 12 3 22.5 3;l 13.5 9 20 17 1.8;l 20 9 13.5 17 1.8"),
    ("arrow.backward", "l 4 12 20 12 2;p 2 10.5 5.5 4 12 10.5 18.5"),
    ("arrow.forward", "l 4 12 20 12 2;p 2 13.5 5.5 20 12 13.5 18.5"),
    ("arrow.down.circle", "o 12 12 9.5 1.8;l 12 6.5 12 16.5 1.8;p 1.8 7.5 12.5 12 17 16.5 12.5"),
    ("briefcase", "R 2 7 20 13 2.5 1.7;R 8.5 3.5 7 4.5 1.5 1.7;l 2 12.5 22 12.5 1.5"),
    ("camera", "q 1.7 2.5 8.5 7.5 8.5 9 5.5 15 5.5 16.5 8.5 21.5 8.5 21.5 20 2.5 20;o 12 13.5 3.8 1.7"),
    ("captions.bubble", "R 2 3.5 20 14 3.5 1.7;f 6 16.5 6 21.5 11.5 16.5;l 6 9.5 10 9.5 1.6;l 12.5 9.5 18 9.5 1.6;l 6 13 13 13 1.6;l 15.5 13 18 13 1.6"),
    ("clock.arrow.circlepath", "a 12.5 12 8.5 -70 230 1.8;f 2 8.5 7.5 10 4.5 4.5;p 1.8 12.5 7.5 12.5 12 15.5 14"),
    ("envelope", "R 1.5 4.5 21 15 3 1.7;p 1.7 2.5 6 12 13 21.5 6"),
    ("externaldrive", "q 1.7 5.5 6 18.5 6 22 13 22 18 2 18 2 13;l 2 13 22 13 1.6;c 18.5 15.5 1.1"),
    ("gamecontroller", "q 1.7 7 5 17 5 21 9 23 18 21 21 17.5 19.5 15 16 9 16 6.5 19.5 3 21 1 18 3 9;l 7.5 9 7.5 13 1.6;l 5.5 11 9.5 11 1.6;c 16 9.5 1.1;c 18 12 1.1"),
    ("gearshape", "q 1.7 9.53 4.81 10.09 2.18 13.91 2.18 14.47 4.81 15.33 5.17 17.59 3.71 20.29 6.41 18.83 8.67 19.19 9.53 21.82 10.09 21.82 13.91 19.19 14.47 18.83 15.33 20.29 17.59 17.59 20.29 15.33 18.83 14.47 19.19 13.91 21.82 10.09 21.82 9.53 19.19 8.67 18.83 6.41 20.29 3.71 17.59 5.17 15.33 4.81 14.47 2.18 13.91 2.18 10.09 4.81 9.53 5.17 8.67 3.71 6.41 6.41 3.71 8.67 5.17;o 12 12 3 1.7"),
    ("hifispeaker", "R 5 2 14 20 2.5 1.7;o 12 15 3.5 1.7;c 12 7 1.6"),
    ("info.circle", "o 12 12 9.5 1.8;c 12 7.5 1.3;l 12 11 12 17 2;l 10 11 12 11 1.5;l 9.5 17 14.5 17 1.5"),
    ("internaldrive", "R 1.5 6.5 21 11 2.5 1.6;l 1.5 12 22.5 12 1.4;l 5 14.2 5 15.6 1.1;l 7.5 14.2 7.5 15.6 1.1;l 10 14.2 10 15.6 1.1;l 12.5 14.2 12.5 15.6 1.1;l 15 14.2 15 15.6 1.1;c 19 14.9 1"),
    ("laptopcomputer", "R 4 4 16 11.5 2 1.6;r 1 17 22 2.5 1.2"),
    ("line.3.horizontal", "l 3 6 21 6 1.9;l 3 12 21 12 1.9;l 3 18 21 18 1.9"),
    ("lock.shield", "q 1.7 12 2 20 5 20 12 12 22 4 12 4 5;r 8.8 11 6.4 5 1;a 12 10 2 180 360 1.4;l 10 10 10 11.5 1.4;l 14 10 14 11.5 1.4"),
    ("mic", "R 8.5 2 7 12.5 3.5 1.7;a 12 9.5 6.5 0 180 1.8;l 12 16 12 21 1.8"),
    ("person.text.rectangle", "R 1.5 4 21 16 3 1.6;o 8 10 2.4 1.5;a 8 18 4.5 220 320 1.5;l 13.5 9 19 9 1.5;l 13.5 12.5 19 12.5 1.5;l 13.5 16 17 16 1.5"),
    ("printer", "R 2 8 20 10 2.5 1.6;R 6 2.5 12 5.5 1 1.6;R 6.5 14 11 7.5 1 1.6;c 18.5 11 1"),
    ("shield", "q 1.8 12 2.5 20 5.5 20 12 12 21.5 4 12 4 5.5"),
    ("airplane", "f 22 12 20.5 13.5 15 13.5 10.5 21.5 8.5 21.5 11 13.5 5.5 13.5 3.5 16 2 16 3 12 2 8 3.5 8 5.5 10.5 11 10.5 8.5 2.5 10.5 2.5 15 10.5 20.5 10.5"),
    ("alarm", "o 12 13 8 1.8;p 1.8 12 8.5 12 13 15 15;l 3.5 5.5 6.5 3 1.8;l 20.5 5.5 17.5 3 1.8;l 6 20 4.5 21.5 1.8;l 18 20 19.5 21.5 1.8"),
    ("archivebox", "R 2 3.5 20 5 1.5 1.6;q 1.6 3.5 8.5 20.5 8.5 20.5 19 19 20.5 5 20.5 3.5 19;l 9.5 12.5 14.5 12.5 1.8"),
    ("arrow.clockwise", "a 12 13 8 -30 270 2;f 21.8 9 15 11.5 19.8 5.2"),
    ("arrow.down.right.and.arrow.up.left", "l 3 3 10 10 1.8;p 1.8 10 5 10 10 5 10;l 21 21 14 14 1.8;p 1.8 14 19 14 14 19 14"),
    ("arrow.up.left.and.arrow.down.right", "l 4 4 10.5 10.5 1.8;p 1.8 4 9.5 4 4 9.5 4;l 20 20 13.5 13.5 1.8;p 1.8 20 14.5 20 20 14.5 20"),
    ("arrow.triangle.2.circlepath", "a 12 12 8 200 330 1.8;f 21 6.5 20.5 12 15.5 9.5;a 12 12 8 20 150 1.8;f 3 17.5 3.5 12 8.5 14.5"),
    ("arrow.up.arrow.down", "l 7.5 4 7.5 20 1.8;p 1.8 3.5 8 7.5 4 11.5 8;l 16.5 4 16.5 20 1.8;p 1.8 12.5 16 16.5 20 20.5 16"),
    ("arrow.up.forward.app", "p 1.8 11 4 5.5 4 3.5 6 3.5 18.5 5.5 20.5 18 20.5 20 18.5 20 13;l 11 13 20.5 3.5 1.8;p 1.8 14 3.5 20.5 3.5 20.5 10"),
    ("arrow.uturn.forward", "p 2 20 9 9 9 7.5 9 4 12.5 4 15.5 7.5 19 15 19;p 2 16 5 20 9 16 13"),
    ("bag", "R 4 8.5 16 12.5 2.5 1.7;a 12 8.5 3.6 180 360 1.7"),
    ("bluetooth", "p 2 6.5 7.5 17 16.5 12 21 12 3 17 7.5 6.5 16.5"),
    ("book", "p 1.6 12 6 8.5 4 3 4 3 18.5 8.5 18.5 12 20.5 15.5 18.5 21 18.5 21 4 15.5 4 12 6 12 20.5"),
    ("chevron.left.forwardslash.chevron.right", "p 2 7 6.5 2.5 12 7 17.5;p 2 17 6.5 21.5 12 17 17.5;l 14 4 10 20 1.8"),
    ("chevron.up", "p 2.2 5 15.5 12 8.5 19 15.5"),
    ("circle", "o 12 12 9.5 1.8"),
    ("clock", "o 12 12 9.5 1.8;p 1.8 12 6.5 12 12 15.5 14"),
    ("cpu", "R 6 6 12 12 2 1.6;r 9.5 9.5 5 5 1;l 9 2.5 9 5 1.4;l 12 2.5 12 5 1.4;l 15 2.5 15 5 1.4;l 9 19 9 21.5 1.4;l 12 19 12 21.5 1.4;l 15 19 15 21.5 1.4;l 2.5 9 5 9 1.4;l 2.5 12 5 12 1.4;l 2.5 15 5 15 1.4;l 19 9 21.5 9 1.4;l 19 12 21.5 12 1.4;l 19 15 21.5 15 1.4"),
    ("creditcard", "R 1.5 4.5 21 15 2.5 1.6;r 1.5 8 21 3 0;l 5 15.5 9 15.5 1.6"),
    ("crop", "p 1.8 6 2 6 18 22 18;p 1.8 2 6 18 6 18 22"),
    ("doc", "q 1.6 5 2.5 14 2.5 19 7.5 19 19.5 17.5 21.5 6.5 21.5 5 19.5;p 1.6 14 2.5 14 7.5 19 7.5"),
    ("doc.text", "q 1.6 5 2.5 14 2.5 19 7.5 19 19.5 17.5 21.5 6.5 21.5 5 19.5;p 1.6 14 2.5 14 7.5 19 7.5;l 8.5 12 15.5 12 1.5;l 8.5 15.5 15.5 15.5 1.5"),
    ("doc.on.clipboard", "R 4 4 16 18 2.5 1.6;r 8.5 2 7 4 1.2;l 8 11 16 11 1.5;l 8 14.5 16 14.5 1.5;l 8 18 13 18 1.5"),
    ("doc.on.doc", "R 8 6.5 13 15.5 2.5 1.6;p 1.6 15.5 4 15.5 3.5 14 2 4.5 2 3 3.5 3 15 4.5 16.5 5.5 16.5"),
    ("ellipsis", "c 5 12 1.8;c 12 12 1.8;c 19 12 1.8"),
    ("eye", "a 12 18 10.5 -150 -30 1.7;a 12 6 10.5 30 150 1.7;c 12 12 3.2"),
    ("eye.slash", "a 12 18 10.5 -150 -30 1.7;a 12 6 10.5 30 150 1.7;c 12 12 3.2;-l 3.5 3.5 20.5 20.5 3.6;l 3.5 3.5 20.5 20.5 1.7"),
    ("eyeglasses", "o 6.5 14 4 1.7;o 17.5 14 4 1.7;a 12 14 2 200 340 1.6;p 1.6 2.5 13 2.5 9 4 6.5;p 1.6 21.5 13 21.5 9 20 6.5"),
    ("face.smiling", "o 12 12 9.5 1.7;e 9 9.5 1.2 1.7;e 15 9.5 1.2 1.7;a 12 12 5 30 150 1.7"),
    ("figure.run", "c 15 4 2.2;p 2 9 10.5 12 8 15.5 9 14 14 17 17 15.5 21.5;p 2 14 14 10.5 16 6.5 15;p 2 15.5 9 18 12 21 12;p 2 12 8 9 12"),
    ("flag", "l 5 2.5 5 22 1.8;q 1.6 5 4 9 2.5 13 4.5 18.5 3 18.5 13 13 14.5 9 12.5 5 14"),
    ("gobackward.10", "a 12 13 8.5 -60 225 1.7;f 1.5 9 8.5 11 4 4.5;g 7 16.5 9 700 0 10"),
    ("goforward.10", "a 12 13 8.5 -45 240 1.7;f 22.5 9 15.5 11 20 4.5;g 7 16.5 9 700 0 10"),
    ("graduationcap", "q 1.6 12 4 23 9 12 14 1 9;q 1.6 6 11.5 6 16.5 12 19 18 16.5 18 11.5;l 21 9.5 21 15 1.6"),
    ("heart", "q 1.8 12 20 3.5 12 2.5 8 4 5 7 3.8 10 4.5 12 7 14 4.5 17 3.8 20 5 21.5 8 20.5 12"),
    ("heart.fill", "c 7.5 8.5 5;c 16.5 8.5 5;f 3 11 12 20.5 21 11 12 7"),
    ("highlighter", "q 1.6 14 3 20.5 9.5 12 18 9.5 18 6 14.5 6 12;f 6 15.5 8.5 18 6 20.5 3.5 20.5 3.5 18;l 3 22 21 22 1.6"),
    ("house", "p 1.9 2.5 11.5 12 3 21.5 11.5;q 1.8 5 9 5 21 10 21 10 15 14 15 14 21 19 21 19 9"),
    ("macwindow.badge.plus", "R 1.5 3.5 18 15 2.5 1.6;l 1.5 7.5 19.5 7.5 1.4;-c 19 18 5;l 19 14.5 19 21.5 1.8;l 15.5 18 22.5 18 1.8"),
    ("memorychip", "R 3 6.5 18 11 2 1.6;l 6.5 3.5 6.5 6.5 1.4;l 10 3.5 10 6.5 1.4;l 14 3.5 14 6.5 1.4;l 17.5 3.5 17.5 6.5 1.4;l 6.5 17.5 6.5 20.5 1.4;l 10 17.5 10 20.5 1.4;l 14 17.5 14 20.5 1.4;l 17.5 17.5 17.5 20.5 1.4"),
    ("message", "e 12 11 10 8.5;f 4 15 3 21.5 10.5 18;-e 12 11 8.3 6.8"),
    ("minus", "l 4 12 20 12 2"),
    ("minus.magnifyingglass", "o 10 10 6.8 2;l 15 15 21 21 2.6;l 7 10 13 10 1.8"),
    ("paintbrush", "l 20.5 3.5 12.5 11.5 2;q 1.6 12 12 8 13.2 5.8 16 3.5 20.5 8 18.2 10.8 16 12 13.2"),
    ("paintpalette", "q 1.7 12 2.5 18 3.5 21.5 8.5 21.5 13.5 18.5 15 15 14.5 13.5 16 14.5 19 12 21.5 6 20.5 2.5 15 2.5 9 6 4;c 7.5 10 1.5;c 11 6.5 1.5;c 16 7.5 1.5;c 7 15 1.5"),
    ("paperplane", "q 1.7 2.5 11 21.5 2.5 13 21.5 10.5 13.5;l 10.5 13.5 21.5 2.5 1.6"),
    ("pencil", "q 1.7 16.5 3 21 7.5 8 20.5 3 21 3.5 16;l 14 5.5 18.5 10 1.6"),
    ("pencil.tip", "f 12 2 14.3 7.5 9.7 7.5;q 1.7 12 2.5 18.5 20.5 5.5 20.5"),
    ("phone.fill", "f 6.5 2.5 9.5 3 11 7.5 9 10 14 15 16.5 13 21 14.5 21.5 17.5 19 21 14 20 8 15 4 10 3 5"),
    ("pin.slash", "q 1.6 8 2.5 16 2.5 15 5 15 10 18 14 6 14 9 10 9 5;l 12 14 12 21.5 1.8;-l 3 3 21 21 3.6;l 3 3 21 21 1.7"),
    ("plus", "l 12 4 12 20 2;l 4 12 20 12 2"),
    ("plus.forwardslash.minus", "l 6 3 6 11 1.8;l 2 7 10 7 1.8;l 14 17 22 17 1.8;l 18 4 6 20 1.8"),
    ("plus.square.on.square", "R 8 8 14 14 2.5 1.6;p 1.6 16 4 16 3.5 14.5 2 3.5 2 2 3.5 2 14.5 3.5 16 4 16;l 15 11.5 15 18.5 1.6;l 11.5 15 18.5 15 1.6"),
    ("power", "a 12 13 8.5 -55 235 1.9;l 12 2 12 11 1.9"),
    ("puzzlepiece", "r 3 8 13 13 2;c 9.5 5.6 2.8;c 18.4 14.5 2.8;-r 4.7 9.7 9.6 9.6 0.8;-c 9.5 5.6 1.1;-r 8.4 5.6 2.2 4.6 0.3;-c 18.4 14.5 1.1;-r 13.8 13.4 4.6 2.2 0.3"),
    ("rectangle", "R 1.5 4.5 21 15 2.5 1.8"),
    ("repeat", "p 1.8 3.5 11 3.5 8 5.5 6 20 6;p 1.8 17 3 20 6 17 9;p 1.8 20.5 13 20.5 16 18.5 18 4 18;p 1.8 7 21 4 18 7 15"),
    ("repeat.1", "p 1.8 3.5 11 3.5 8 5.5 6 20 6;p 1.8 17 3 20 6 17 9;p 1.8 20.5 13 20.5 16 18.5 18 4 18;p 1.8 7 21 4 18 7 15;p 1.5 11 10.5 12.5 9.5 12.5 14.5"),
    ("rotate.right", "R 3 10 12 11 2 1.6;a 12 10 7 -90 0 1.7;f 19 9 22.5 9.5 19.5 13.5"),
    ("scissors", "o 6.5 6 3.2 1.7;o 6.5 18 3.2 1.7;l 9 8 21.5 18 1.7;l 9 16 21.5 6 1.7"),
    ("shippingbox", "q 1.7 12 2 21 6.5 21 17.5 12 22 3 17.5 3 6.5;p 1.7 3 6.5 12 11 21 6.5;l 12 11 12 22 1.7;l 7.5 4.3 16.5 8.8 1.5"),
    ("shuffle", "p 1.8 2.5 6.5 7 6.5 16 17.5 21 17.5;p 1.8 18 14.5 21 17.5 18 20.5;p 1.8 2.5 17.5 7 17.5 16 6.5 21 6.5;p 1.8 18 3.5 21 6.5 18 9.5"),
    ("signature", "p 1.7 2 15 5 7 7.5 4 9 6 7 14 8 18 11.5 11 13 14 15.5 11.5 17 14 21 13;l 2 20 22 20 1.5"),
    ("square.and.arrow.down", "p 1.8 8 8.5 5 8.5 5 21.5 19 21.5 19 8.5 16 8.5;l 12 2.5 12 15 1.8;p 1.8 8 11 12 15 16 11"),
    ("square.grid.3x3.fill", "r 2 2 5.5 5.5 1.3;r 9.25 2 5.5 5.5 1.3;r 16.5 2 5.5 5.5 1.3;r 2 9.25 5.5 5.5 1.3;r 9.25 9.25 5.5 5.5 1.3;r 16.5 9.25 5.5 5.5 1.3;r 2 16.5 5.5 5.5 1.3;r 9.25 16.5 5.5 5.5 1.3;r 16.5 16.5 5.5 5.5 1.3"),
    ("square.on.square", "R 7.5 7.5 14.5 14.5 2.5 1.6;p 1.6 16.5 4 16.5 3.5 15 2 3.5 2 2 3.5 2 15 3.5 16.5 4 16.5"),
    ("square.stack", "R 3 8 18 13.5 2.5 1.6;l 5.5 5 18.5 5 1.6;l 8 2 16 2 1.6"),
    ("star", "q 1.6 12 2.5 14.8 8.3 21.2 9.1 16.5 13.4 17.7 19.8 12 16.7 6.3 19.8 7.5 13.4 2.8 9.1 9.2 8.3"),
    ("star.fill", "f 12 2.5 14.8 8.3 21.2 9.1 16.5 13.4 17.7 19.8 12 16.7 6.3 19.8 7.5 13.4 2.8 9.1 9.2 8.3"),
    ("stopwatch", "o 12 13.5 8 1.8;l 12 2.5 12 5 1.8;l 9.5 2.5 14.5 2.5 1.8;l 12 13.5 12 8.5 1.8;l 18.5 5.5 20 7 1.6"),
    ("tag", "q 1.7 2.5 3.5 11 3.5 21 13.5 13 21.5 2.5 11;c 7.5 8 1.4"),
    ("terminal", "R 1.5 3.5 21 17 3 1.6;p 1.8 6 9 9 12 6 15;l 11 15.5 17 15.5 1.8"),
    ("text.alignleft", "l 3 5 21 5 1.8;l 3 10 15 10 1.8;l 3 15 21 15 1.8;l 3 20 13 20 1.8"),
    ("text.aligncenter", "l 3 5 21 5 1.8;l 6 10 18 10 1.8;l 3 15 21 15 1.8;l 7 20 17 20 1.8"),
    ("text.alignright", "l 3 5 21 5 1.8;l 9 10 21 10 1.8;l 3 15 21 15 1.8;l 11 20 21 20 1.8"),
    ("video", "R 1.5 6 14 12 2.5 1.6;f 17.5 10 22.5 7 22.5 17 17.5 14"),
    ("waveform.path.ecg", "p 1.8 1.5 12 6 12 8 7 11 18 14 4 16.5 14 18 12 22.5 12"),
    ("wrench.and.screwdriver", "l 3.5 20.5 7.5 16.5 3.6;l 7.5 16.5 17.5 6.5 1.7;f 17 5 19 3 21 5 19 7;a 6.5 6.5 4 -20 250 1.8;l 9 9 20 20 2.6"),
    ("xmark", "l 5 5 19 19 2.2;l 19 5 5 19 2.2"),
];

/// o desenho próprio de `nome`, ou None se não houver
pub fn desenho(nome: &str) -> Option<&'static str> {
    TABELA.iter().find(|(n, _)| *n == nome).map(|(_, d)| *d)
}
/// os nomes que o WacOS sabe desenhar sozinho
pub fn nomes() -> impl Iterator<Item = &'static str> {
    TABELA.iter().map(|(n, _)| *n)
}

pub struct Simbolo {
    pub geo: ID2D1Geometry,
    pub sec: Option<ID2D1Geometry>,
}

fn grau(a: f32) -> (f32, f32) {
    let r = a.to_radians();
    (r.cos(), r.sin())
}
unsafe fn caminho(f: &ID2D1Factory, abrir: impl FnOnce(&ID2D1GeometrySink)) -> Option<ID2D1Geometry> {
    let g = f.CreatePathGeometry().ok()?;
    let sk = g.Open().ok()?;
    sk.SetFillMode(D2D1_FILL_MODE_WINDING);
    abrir(&sk);
    sk.Close().ok()?;
    g.cast().ok()
}
/// um traço de largura `t` virando área (ponta e junção redondas)
unsafe fn tracar(f: &ID2D1Factory, g: &ID2D1Geometry, t: f32) -> Option<ID2D1Geometry> {
    let props = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, ..Default::default() };
    let ss = f.CreateStrokeStyle(&props, None).ok()?;
    caminho(f, |sk| {
        let _ = g.Widen(t, &ss, None, 0.02, sk);
    })
}
unsafe fn arco(sk: &ID2D1GeometrySink, x: f32, y: f32, r: f32, a0: f32, a1: f32) {
    // em pedaços de até 90° (o AddArc escolhe o lado pelo tamanho)
    let n = ((a1 - a0).abs() / 90.0).ceil().max(1.0) as i32;
    for i in 1..=n {
        let a = a0 + (a1 - a0) * i as f32 / n as f32;
        let (c, s) = grau(a);
        sk.AddArc(&D2D1_ARC_SEGMENT { point: pt(x + r * c, y + r * s), size: D2D_SIZE_F { width: r, height: r }, rotationAngle: 0.0, sweepDirection: if a1 >= a0 { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE }, arcSize: D2D1_ARC_SIZE_SMALL });
    }
}
unsafe fn letra(f: &ID2D1Factory, x: f32, y: f32, tam: f32, peso: f32, it: bool, c: &str) -> Option<ID2D1Geometry> {
    let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
    let mut col = None;
    dw.GetSystemFontCollection(&mut col, false).ok()?;
    let col = col?;
    let mut i = 0u32;
    let mut ok = windows::Win32::Foundation::BOOL(0);
    col.FindFamilyName(windows::core::w!("Segoe UI"), &mut i, &mut ok).ok()?;
    let fam = col.GetFontFamily(i).ok()?;
    let fonte = fam.GetFirstMatchingFont(DWRITE_FONT_WEIGHT(peso as i32), DWRITE_FONT_STRETCH_NORMAL, if it { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL }).ok()?;
    let face = fonte.CreateFontFace().ok()?;
    let cps: Vec<u32> = c.chars().map(|c| c as u32).collect();
    let mut gs = vec![0u16; cps.len()];
    face.GetGlyphIndices(cps.as_ptr(), cps.len() as u32, gs.as_mut_ptr()).ok()?;
    let g = f.CreatePathGeometry().ok()?;
    let sk = g.Open().ok()?;
    face.GetGlyphRunOutline(tam, gs.as_ptr(), None, None, gs.len() as u32, false, false, &sk).ok()?;
    sk.Close().ok()?;
    let m = mat::trans(x, y);
    Some(f.CreateTransformedGeometry(&g, &m).ok()?.cast().ok()?)
}
unsafe fn primitiva(f: &ID2D1Factory, cmd: &str, v: &[f32], texto: &str) -> Option<ID2D1Geometry> {
    let n = |i: usize| v.get(i).copied().unwrap_or(0.0);
    let pontos = |de: usize| -> Vec<D2D_POINT_2F> { v[de.min(v.len())..].chunks(2).filter(|c| c.len() == 2).map(|c| pt(c[0], c[1])).collect() };
    Some(match cmd {
        "c" => f.CreateEllipseGeometry(&D2D1_ELLIPSE { point: pt(n(0), n(1)), radiusX: n(2), radiusY: n(2) }).ok()?.cast().ok()?,
        "e" => f.CreateEllipseGeometry(&D2D1_ELLIPSE { point: pt(n(0), n(1)), radiusX: n(2), radiusY: n(3) }).ok()?.cast().ok()?,
        "o" => {
            let e: ID2D1Geometry = f.CreateEllipseGeometry(&D2D1_ELLIPSE { point: pt(n(0), n(1)), radiusX: n(2), radiusY: n(2) }).ok()?.cast().ok()?;
            tracar(f, &e, n(3))?
        }
        "r" => f.CreateRoundedRectangleGeometry(&crate::rr(crate::rf(n(0), n(1), n(0) + n(2), n(1) + n(3)), n(4), n(4))).ok()?.cast().ok()?,
        "R" => {
            let r: ID2D1Geometry = f.CreateRoundedRectangleGeometry(&crate::rr(crate::rf(n(0), n(1), n(0) + n(2), n(1) + n(3)), n(4), n(4))).ok()?.cast().ok()?;
            tracar(f, &r, n(5))?
        }
        "l" => {
            let g = caminho(f, |sk| {
                sk.BeginFigure(pt(n(0), n(1)), D2D1_FIGURE_BEGIN_HOLLOW);
                sk.AddLine(pt(n(2), n(3)));
                sk.EndFigure(D2D1_FIGURE_END_OPEN);
            })?;
            tracar(f, &g, n(4))?
        }
        "p" | "q" => {
            let ps = pontos(1);
            let g = caminho(f, |sk| {
                if let Some(p0) = ps.first() {
                    sk.BeginFigure(*p0, D2D1_FIGURE_BEGIN_HOLLOW);
                    sk.AddLines(&ps[1..]);
                    sk.EndFigure(if cmd == "q" { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
                }
            })?;
            tracar(f, &g, n(0))?
        }
        "f" => {
            let ps = pontos(0);
            let g = caminho(f, |sk| {
                if let Some(p0) = ps.first() {
                    sk.BeginFigure(*p0, D2D1_FIGURE_BEGIN_FILLED);
                    sk.AddLines(&ps[1..]);
                    sk.EndFigure(D2D1_FIGURE_END_CLOSED);
                }
            })?;
            // cantos de leve arredondados, como nos símbolos (meia unidade de traço por fora)
            let borda = tracar(f, &g, 0.9)?;
            unir(f, &g, &borda, D2D1_COMBINE_MODE_UNION)?
        }
        "B" => {
            if v.len() < 8 {
                return None;
            }
            caminho(f, |sk| {
                sk.BeginFigure(pt(v[0], v[1]), D2D1_FIGURE_BEGIN_FILLED);
                for c in v[2..].chunks(6).filter(|c| c.len() == 6) {
                    sk.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(c[0], c[1]), point2: pt(c[2], c[3]), point3: pt(c[4], c[5]) });
                }
                sk.EndFigure(D2D1_FIGURE_END_CLOSED);
            })?
        }
        "a" => {
            let (c0, s0) = grau(n(3));
            let g = caminho(f, |sk| {
                sk.BeginFigure(pt(n(0) + n(2) * c0, n(1) + n(2) * s0), D2D1_FIGURE_BEGIN_HOLLOW);
                arco(sk, n(0), n(1), n(2), n(3), n(4));
                sk.EndFigure(D2D1_FIGURE_END_OPEN);
            })?;
            tracar(f, &g, n(5))?
        }
        "A" => {
            let (c0, s0) = grau(n(3));
            caminho(f, |sk| {
                sk.BeginFigure(pt(n(0), n(1)), D2D1_FIGURE_BEGIN_FILLED);
                sk.AddLine(pt(n(0) + n(2) * c0, n(1) + n(2) * s0));
                arco(sk, n(0), n(1), n(2), n(3), n(4));
                sk.EndFigure(D2D1_FIGURE_END_CLOSED);
            })?
        }
        "g" => letra(f, n(0), n(1), n(2), n(3), n(4) > 0.5, texto)?,
        _ => return None,
    })
}
unsafe fn unir(f: &ID2D1Factory, a: &ID2D1Geometry, b: &ID2D1Geometry, modo: D2D1_COMBINE_MODE) -> Option<ID2D1Geometry> {
    caminho(f, |sk| {
        let _ = a.CombineWithGeometry(b, modo, None, 0.02, sk);
    })
}
/// monta o desenho (camada principal e secundária) numa geometria de `f`
pub unsafe fn montar(f: &ID2D1Factory, nome: &str) -> Option<Simbolo> {
    let d = desenho(nome)?;
    let mut camadas: [Option<ID2D1Geometry>; 2] = [None, None];
    let mut k = 0;
    for parte in d.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        if parte == "s" {
            k = 1;
            continue;
        }
        let (menos, parte) = match parte.strip_prefix('-') {
            Some(p) => (true, p),
            None => (false, parte),
        };
        let mut it = parte.split_whitespace();
        let cmd = it.next().unwrap_or("");
        let resto: Vec<&str> = it.collect();
        // "g": o último pedaço é o texto
        let (nums, texto) = if cmd == "g" { (&resto[..resto.len().saturating_sub(1)], resto.last().copied().unwrap_or("")) } else { (&resto[..], "") };
        let v: Vec<f32> = nums.iter().filter_map(|x| x.parse().ok()).collect();
        let Some(g) = primitiva(f, cmd, &v, texto) else { continue };
        // um recorte vale para as duas camadas (o furo atravessa o símbolo inteiro)
        if menos {
            for c in camadas.iter_mut() {
                if let Some(a) = c.as_ref() {
                    *c = unir(f, a, &g, D2D1_COMBINE_MODE_EXCLUDE);
                }
            }
        } else {
            camadas[k] = Some(match camadas[k].as_ref() {
                Some(a) => unir(f, a, &g, D2D1_COMBINE_MODE_UNION)?,
                None => g,
            });
        }
    }
    let [geo, sec] = camadas;
    Some(Simbolo { geo: geo?, sec })
}

static CACHE: Global<Option<HashMap<(usize, String), Option<Simbolo>>>> = Global::new(None);

/// Desenha o símbolo próprio `nome` centrado em `caixa` (mantendo a proporção, pela caixa do desenho), como o
/// simbolo::draw fazia com os .svg. `traco`: engorda o contorno em px de tela; `opacidade2`: a camada secundária.
pub unsafe fn draw(rt: &ID2D1RenderTarget, nome: &str, caixa: RectF, b: &ID2D1Brush, traco: f32, opacidade2: f32) -> bool {
    let Ok(f) = rt.GetFactory() else { return false };
    let cache = CACHE.get().get_or_insert_with(HashMap::new);
    let s = cache.entry((windows::core::Interface::as_raw(&f) as usize, nome.to_string())).or_insert_with(|| montar(&f, nome));
    let Some(s) = s else { return false };
    let Some(g) = caixa_de(s) else { return false };
    let gw = (g.right - g.left).max(0.01);
    let gh = (g.bottom - g.top).max(0.01);
    let (bw, bh) = (caixa.right - caixa.left, caixa.bottom - caixa.top);
    let k = (bw / gw).min(bh / gh);
    let x = caixa.left + (bw - gw * k) / 2.0 - g.left * k;
    let y = caixa.top + (bh - gh * k) / 2.0 - g.top * k;
    let mut old = Matrix3x2::default();
    rt.GetTransform(&mut old);
    rt.SetTransform(&mat::mul(&mat::mul(&mat::scale(k, k, 0.0, 0.0), &mat::trans(x, y)), &old));
    rt.FillGeometry(&s.geo, b, None);
    if traco > 0.0 {
        rt.DrawGeometry(&s.geo, b, 2.0 * traco / k, None);
    }
    if let Some(sec) = &s.sec {
        let op = b.GetOpacity();
        b.SetOpacity(op * opacidade2);
        rt.FillGeometry(sec, b, None);
        b.SetOpacity(op);
    }
    rt.SetTransform(&old);
    true
}
/// a largura do símbolo próprio desenhado com a altura `h`
pub unsafe fn largura(f: &ID2D1Factory, nome: &str, h: f32) -> Option<f32> {
    let cache = CACHE.get().get_or_insert_with(HashMap::new);
    let s = cache.entry((windows::core::Interface::as_raw(f) as usize, nome.to_string())).or_insert_with(|| montar(f, nome));
    let g = caixa_de(s.as_ref()?)?;
    Some((g.right - g.left).max(0.01) * h / (g.bottom - g.top).max(0.01))
}
unsafe fn caixa_de(s: &Simbolo) -> Option<D2D_RECT_F> {
    let mut g = s.geo.GetBounds(None).ok()?;
    if let Some(sec) = &s.sec {
        if let Ok(b) = sec.GetBounds(None) {
            g = D2D_RECT_F { left: g.left.min(b.left), top: g.top.min(b.top), right: g.right.max(b.right), bottom: g.bottom.max(b.bottom) };
        }
    }
    Some(g)
}

/// Folha de conferência (só para quem desenvolve): cada nome com o desenho próprio à esquerda e, se a SF Pro
/// estiver no PC, o glifo dela à direita, num PNG.
pub fn folha(png: &str) -> windows::core::Result<()> {
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        crate::sf_simbolos::esperar(std::time::Duration::from_secs(60));
        let nomes: Vec<&str> = nomes().collect();
        let (cel, cols) = (44.0f32, 10usize);
        let linhas = nomes.len().div_ceil(cols);
        let (w, h) = ((cols as f32 * cel * 2.0) as u32, (linhas as f32 * (cel + 12.0)) as u32);
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let bmp = wic.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let f: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
        let rt = f.CreateWicBitmapRenderTarget(&bmp, &props)?;
        let br = rt.CreateSolidColorBrush(&crate::col(0.0, 0.0, 0.0, 1.0), None)?;
        let b: ID2D1Brush = br.cast()?;
        rt.BeginDraw();
        rt.Clear(Some(&crate::col(1.0, 1.0, 1.0, 1.0)));
        for (i, n) in nomes.iter().enumerate() {
            let (x, y) = ((i % cols) as f32 * cel * 2.0, (i / cols) as f32 * (cel + 12.0));
            draw(&rt, n, crate::rf(x + 8.0, y + 6.0, x + cel - 4.0, y + cel - 6.0), &b, 0.0, 0.45);
            crate::sf_simbolos::draw(&rt, n, crate::rf(x + cel + 4.0, y + 6.0, x + 2.0 * cel - 8.0, y + cel - 6.0), &b, crate::sf_simbolos::REGULAR, 0.0);
        }
        rt.EndDraw(None, None)?;
        crate::app2d::salvar_png(&bmp, png)
    }
}
