# Barra de título do Mac: matriz de apps (05/12/2026)

Como a WacOSWindow.dll trata cada tipo de janela, o que foi conferido e o que falta. Ferramentas:
`C:\Users\Public\tb-diag.ps1` (marcas da DLL em cada janela: MacJanela, MacJanelaPropria, MacJanelaRecusa,
MacJanelaLeve, retângulos e estilos, só leitura), `C:\Users\Public\tb-janela.py` (janela Win32 descartável, com Mica
ou branca; `dll=<caminho>` carrega a DLL nova pela entrada WacOSPropria sem instalar), `leo-janela.ps1` (foto com
CAPTUREBLT). Fotos em `C:\Users\Public\wac-fotos\tb-*.png`. Rodar tudo pelo WMI (a DLL não entra em processo aberto
pelo contêiner do Claude).

`MacJanelaRecusa` = motivo | (x << 4) | (y << 16): 1 botões do app não medidos, 2 desenho do app debaixo dos botões do
Mac (x, y em px da barra). Recusada, a janela fica com a barra do próprio app (botões do Windows).

| Tipo | Exemplos | Modo da DLL | Estado em 05/12 |
|---|---|---|---|
| Win32 clássico (barra do Windows) | Bloco de Notas antigo, diálogos, instaladores, Ableton, REAPER | 1: recorte arredondado, barra pintada pela DLL, faixa com os botões e o título | ok (janela de teste branca) |
| Win32 com Mica/Acrylic do DWM | janelas com DWMWA_SYSTEMBACKDROP_TYPE 2–4 (Electron com backgroundMaterial, apps novos) | 1 sem recorte: quadro e cantos do DWM, a barra é a Mica | **corrigido em 0930b93** (antes: fundo cinza opaco e borda escura). Foto: tb-mica.png (antes), tb-mica-nova.png (depois) |
| GTK / desenho pela GPU | GIMP 3, Inkscape, Windows Terminal | 1, faixa pinta a cor da barra | sem mudança |
| Chromium com barra própria | Chrome, Discord, Claude, ChatGPT, VS Code, Spotify | 2 (barra_mac_propria=1, experimental): faixa filha por DirectComposition + modo leve (cantos do DWM, animação) | ver abaixo |
| Chrome (versão na tabela do gancho) | 157.0.8103.79, 158.0.8127.37, 158.0.8127.108, 159.0.8154.58, **159.0.8154.112** | 2 + gancho das abas (os botões antes da 1ª aba) | .108 adicionada em 0930b93; no PC (rust-0b33986) estava recusando (motivo 2). 159.0.8154.58 medida em 14/12/2026 (função única com os 16 bytes, slot 123); 159.0.8154.112 medida em 18/12/2026 (tabela 0x108ace28, função 0x36e8340, slot 123, conferida no processo vivo) |
| Edge (versão na tabela do gancho) | 158.0.4370.61, **159.0.4402.55** | 2 + gancho das abas (os botões antes da 1ª aba) | o msedge.dll não tem a função com a assinatura do Chrome; a ranhura 159 da família do BrowserFrameView (derivada zera e chama a base) foi medida no arquivo em 14/12/2026, como no Edge 158.0.4370.45 |
| Brave, Edge, Chrome fora da tabela | | 2 sem gancho: recusa se houver aba debaixo dos botões | 0930b93: bloco cheio debaixo dos botões (aba) também recusa; antes o Brave maximizado ficava com os botões por cima da aba |
| Discord | | 2, grupo da direita (caixa de entrada, ajuda) levado para a borda e setas levadas para depois dos botões | aceito (sem recusa); clique dos grupos levados corrigido em 0930b93 |
| ChatGPT (Electron) | | 2 | recusa (motivo 2, desenho do app debaixo dos botões): fica com a barra dele |
| WinUI 3 com barra própria | WhatsApp (WinUIDesktopWin32WindowClass) | 0 (a barra do Windows é do app, área < 20 pt) | sem a barra do Mac; o modo 2 é só Chromium |
| UWP | Ajustes do Windows (ApplicationFrameWindow) | 0 | idem |
| Firefox / Zen | | 1 quando tem a barra do Windows; com a barra própria do Firefox, 0 | sem mudança; maximizado agora arrasta (abaixo) |
| Office | Word, Excel | 0 (barra própria do Office) | maximizado agora arrasta |
| Qt | OBS, DaVinci | 1 (caminho dos apps que não desenham escondidos no ampliar) | sem mudança |
| Jogos | Roblox, Unity, Unreal, SDL | fora (jogos.rs, janelas.rs fora_de_tudo) | o Roblox já estava na lista |

## Limites e movimento (todas as janelas)

- **Monitor em cima de outro** (Giloca, zuno): a trava da barra de menus no arrasto usava o monitor do retângulo,
  que era sempre o de baixo enquanto a janela estava presa: nunca passava para o de cima. Agora usa o monitor do
  ponteiro e solta quando há outro monitor acima (mj5 `clamp_top_drag`, também no modo leve).
- **Janela fantasma** (Rahul, zuno): arrastando uma maximizada do Chromium com o Snap ligado, o Windows a restaura no
  meio do arrasto e o modo leve chamava a animação de ampliar (foto parada + janela escondida). Agora nada de animação
  dentro do laço de mover (GUI_INMOVESIZE).
- **Maximizada não arrasta** (Giloca): o encaixe do WacOS desliga o do Windows e, sem ele, o Windows não move janela
  maximizada. O GetMsgProc da DLL pega o WM_NCLBUTTONDOWN na barra de uma janela maximizada de verdade, restaura no
  ponto do ponteiro e segue o arrasto (`arrasta_maximizada`, mj6).
- **Janelas sobem no login/ao acordar** (Huli_Reece): não corrigido. No shell.log o Explorador põe a área de trabalho
  em 0,0-3440,1392 várias vezes no login antes de o WacOS pôr 0,30-3440,1342; janelas posicionadas nesse meio-tempo
  por WINDOWPLACEMENT (coordenadas relativas à área de trabalho) ficam 30 px acima. Falta saber quais apps.
- **Cantos quadrados** (ᯠ ᯄ, 🅢🅐🅜): os cantos das janelas de barra própria são os do DWM (atributo 33), que o
  Windows 10 não tem. No 11 o app do YouTube (PWA) aparece arredondado (foto tb-mica.png, à direita).
- **Desfoque nas laterais** (Nile, Calendário e Terminal do WacOS): esperando print; os dois apps não usam o fundo do
  DWM. A sombra do Mac (MacJanelaSombra) pode ser o que ele viu.

## Teste ao vivo com rust-3d346f7 instalado (05/12, 03:10–03:25)

- Chrome 158.0.8127.108: gancho das abas ligado (MacJanelaAbas, sem recusa); botões do Mac antes dos grupos de abas.
  Achado e corrigido (6314a4d): com o Chrome inativo e o Claude cobrindo um dos pontos lidos, a cor atrás dos botões
  ficava na inicial (#202020), um retângulo escuro (a foto do usuário). Agora cada lado é lido à parte e o lado coberto
  vem da foto do próprio app. Fotos tb-chrome-zoom.png (antes) e tb-chrome-zoom2.png (depois).
- Discord: botões do Mac, setas depois deles, caixa de entrada e ajuda na borda direita (tb-discord.png). Clique por
  mensagem direto na janela do Discord (apertar+soltar juntos) abre a caixa de entrada (tb-discord-direto.png); o
  mesmo clique mandado à faixa não abriu com a janela coberta pelo Chrome e inativa, e os cliques seguintes também
  não, até a janela ficar à mostra: o Chromium não processa a entrada como numa janela visível. Com a janela à mostra e
  clique de verdade não foi possível conferir sem simular o mouse.
- Claude: ok (tb-claude.png).
- ChatGPT: recusava (grupo da esquerda seguido dos menus File/Edit/View/Help). 3d346f7 deixa o grupo levar o grupo
  seguinte junto; não conferido ao vivo (a janela estava minimizada pelo usuário).
- Cada instalação deixa mais uma cópia da DLL carregada nos apps abertos (o Discord tinha 12, ~650 KB de código cada);
  só uma está ativa. Some quando o app reabre.

## Falta testar com a DLL instalada

Chrome 158.0.8127.108 (abas depois dos botões, MacJanelaRecusa some), Discord (clique na caixa de entrada pela faixa),
arrastar maximizada sem Snap (Chrome e uma janela comum maximizada) e dois monitores (o PC tem um).

## O que falta para todas as janelas (mapeamento de 05/12)

Hoje a barra do Mac entra em dois casos: janela com a barra padrão do Windows (modo 1) e Chromium/Electron com barra
própria (modo 2). O resto fica com os botões do Windows. Medido nas janelas abertas:

| Família | Como a barra é feita | Exemplos | Dá para fazer? | Como |
|---|---|---|---|---|
| WinUI 3 (WinUIDesktopWin32WindowClass) | botões do Windows numa filha `ReunionWindowingCaptionControls` (3×46 px, canto direito); arrastar pela filha `InputNonClientPointerSource` | WhatsApp, Fotos, Paint novo, Ferramenta de Captura, apps do Windows App SDK | sim, o mais fácil | modo 2 com o lugar dos botões lido da filha (sem medir pixels); esconder a filha dos botões; o ícone+título da esquerda anda para depois dos semáforos (grupo movido) |
| UWP (ApplicationFrameWindow) | barra numa filha `ApplicationFrameTitleBarWindow` do ApplicationFrameHost (mesmo processo da DLL) | Ajustes do Windows, Calculadora/Loja antigas, apps da Loja | sim | faixa filha por cima da filha da barra; botões pela medida; o conteúdo é de outro processo, a barra não |
| XAML Islands com barra própria | janela Win32 + barra desenhada pelo app | Windows Terminal (CASCADIA_HOSTING_WINDOW_CLASS), Bloco de Notas novo | sim, com medida | modo 2 genérico (medir_desenho já acha os três botões pelo desenho) |
| Office | moldura própria (OpusApp, XLMAIN, PPTFrameClass) | Word, Excel, PowerPoint, Outlook | parcial | modo 2 genérico; a faixa da esquerda tem a barra de acesso rápido: grupo movido ou recusa |
| Firefox / Zen com abas na barra | MozillaWindowClass, barra desenhada pelo Gecko | Firefox, Zen | parcial | modo 2 genérico; sem gancho de abas, recusa se houver aba embaixo |
| Qt/Java/GTK com barra própria | frameless | Spotify antigo, alguns players | caso a caso | modo 2 genérico, com recusa |
| WebView2 embutido | Chrome_WidgetWin_1 dentro de outro app (msedgewebview2) | a área do WhatsApp | não precisa | é filha/popup, a janela de fora é que recebe |
| Jogos e tela cheia | — | Roblox, Steam (SDL) | não | ficam de fora de propósito |

Ordem sugerida: (1) WinUI 3, (2) UWP, (3) modo 2 genérico para qualquer janela redimensionável sem a barra do Windows
(Terminal, Bloco de Notas, Office, Firefox), sempre com a recusa ligada (se não couber, fica a barra do app).

## Feito em d672bbf (instalado no PC como rust-d672bbf, 05/12 03:30)

O modo barra própria (barra_mac_propria=1) passou a valer para WinUI 3, UWP (ApplicationFrameWindow), Windows
Terminal, Bloco de Notas novo, Word/Excel/PowerPoint e Firefox/Zen com abas na barra (jogos::classe_barra_propria).
Nesses apps não há grupo movido (eles não aceitam mouse repassado): com o lado esquerdo ocupado, os botões do Mac vão
para a faixa da direita, no lugar dos do Windows, na ordem do semaforos_direita (fechar na ponta).

- WhatsApp (WinUI 3): conferido ao vivo, botões à direita (tb-whatsapp2.png); o shell.log mostra "barra do Mac em
  whatsapp.root.exe".
- Ajustes do Windows (UWP): recebeu a barra (marcas MacJanela/MacJanelaPropria no ApplicationFrameWindow), foto não
  tirada (a janela foi fechada antes).
- Windows Terminal: o gancho entrou (shell.log), sem janela à mostra para foto.
- Office e Firefox: não instalados/abertos aqui; sem teste.

## Botões sempre à esquerda (057a11d, cae0dcf; instalado rust-cae0dcf, 05/12 03:50)

Pedido do usuário: os botões do Mac sempre à esquerda. Fora do Chromium, o que o app desenha debaixo deles (ícone e
título do WhatsApp) agora anda para depois deles, como as setas do Discord; o clique na cópia vai para a filha do app
naquele ponto (em WinUI 3 e UWP, onde a cópia é o ícone e o título, age como a barra: arrastar, duplo clique). A
faixa da direita só fica com os botões quando o que está à esquerda não tem como andar (fileira de abas longa).

- WhatsApp: botões à esquerda, ícone e título depois deles (tb-whatsapp5.png).
- ChatGPT: botões à esquerda, barra lateral/setas/File/Edit/View/Help depois deles, fundo igual à barra
  (tb-chatgpt4-esq.png). Antes de cae0dcf o fundo saía #7F7F7F: o ChatGPT estava todo coberto pelo Chrome, o Chromium
  para de desenhar e a foto do app vinha cinza. Agora janela toda coberta não é medida nem tem a cor trocada.
- Achado no teste: o tb-barra.ps1 deixava a janela "sempre por cima" ao devolvê-la para baixo do Dock; o Shell
  reiniciado então via "tela cheia/apresentação" e não punha o gancho em nada novo até trocar de janela. Script
  corrigido; o WhatsApp foi devolvido ao normal.
