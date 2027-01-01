// Mapas do WacOS: o que entra em maps.apple.com antes do script da página (AddScriptToExecuteOnDocumentCreated).
// Troca a coluna de ícones do site pela barra lateral do Maps do macOS (vidro, busca, Lugares, Recentes, Termos), põe o
// cartão do site flutuando ao lado dela, junta os botões do mapa numa coluna no alto à direita e mostra o tempo do
// centro do mapa no canto. window.__wacos (posto pelo app antes deste arquivo): modo 'tahoe' | 'golden' | 'plano',
// luzes (semáforos da DLL por cima) e dir (os semáforos no canto direito: 84 x 52 pt em vez dos primeiros 84 x 52 da
// esquerda) e os textos traduzidos.
(() => {
  if (window.top !== window || window.__wacosPronto) return;
  window.__wacosPronto = true;
  const C = window.__wacos || { modo: 'tahoe', luzes: true, t: {} };
  const T = (k, d) => (C.t && C.t[k]) || d;
  const SYM = 'https://maps.apple.com/static/maps-app-web-client/images/symbols/';
  const LATERAL = 220;

  // ------------------------------------------------------------------ CSS
  const css = `
  :root { --w-side: ${LATERAL}px; --w-gap: 10px; --w-card-gap: 10px; --w-acc: #0a84ff;
          --w-fg: #1d1d1f; --w-fg2: rgba(60,60,67,.6); --w-glass: rgba(242,242,245,.74); --w-line: rgba(0,0,0,.10);
          --w-field: rgba(118,118,128,.12); --w-hover: rgba(0,0,0,.05); --w-sel: rgba(0,0,0,.08);
          --w-shadow: 0 0 0 .5px rgba(0,0,0,.12), 0 10px 32px rgba(0,0,0,.16); }
  @media (prefers-color-scheme: dark) {
    :root { --w-fg: #f5f5f7; --w-fg2: rgba(235,235,245,.6); --w-glass: rgba(44,44,48,.66); --w-line: rgba(255,255,255,.10);
            --w-field: rgba(118,118,128,.24); --w-hover: rgba(255,255,255,.06); --w-sel: rgba(255,255,255,.10);
            --w-shadow: 0 0 0 .5px rgba(255,255,255,.14), 0 10px 32px rgba(0,0,0,.45); }
  }
  /* satélite e híbrido: a Apple deixa a página escura (body.mw-dark) mesmo no claro; a lateral acompanha */
  body.mw-dark { --w-fg: #f5f5f7; --w-fg2: rgba(235,235,245,.6); --w-glass: rgba(44,44,48,.66); --w-line: rgba(255,255,255,.10);
          --w-field: rgba(118,118,128,.24); --w-hover: rgba(255,255,255,.06); --w-sel: rgba(255,255,255,.10);
          --w-shadow: 0 0 0 .5px rgba(255,255,255,.14), 0 10px 32px rgba(0,0,0,.45); }
  /* liquid glass (macOS 26/27): vidro bem transparente, borda de luz em cima e um fio claro em volta */
  :root { --w-liq-cor: rgba(255,255,255,.42); --w-liq-brilho: linear-gradient(180deg, rgba(255,255,255,.55), rgba(255,255,255,.08) 55%, rgba(255,255,255,.18));
          --w-liq-sombra: inset 0 1px .5px rgba(255,255,255,.9), inset 0 -.5px .5px rgba(255,255,255,.45), 0 0 0 .5px rgba(0,0,0,.08), 0 8px 22px rgba(0,0,0,.14);
          --w-grupo: rgba(255,255,255,.5); --w-grupo-linha: rgba(0,0,0,.08); }
  @media (prefers-color-scheme: dark) {
    :root { --w-liq-cor: rgba(60,62,70,.34); --w-liq-brilho: linear-gradient(180deg, rgba(255,255,255,.16), rgba(255,255,255,.02) 55%, rgba(255,255,255,.07));
            --w-liq-sombra: inset 0 1px .5px rgba(255,255,255,.32), inset 0 -.5px .5px rgba(255,255,255,.12), 0 0 0 .5px rgba(255,255,255,.12), 0 8px 24px rgba(0,0,0,.35);
            --w-grupo: rgba(0,0,0,.30); --w-grupo-linha: rgba(255,255,255,.08); }
  }
  body.mw-dark { --w-liq-cor: rgba(60,62,70,.34); --w-liq-brilho: linear-gradient(180deg, rgba(255,255,255,.16), rgba(255,255,255,.02) 55%, rgba(255,255,255,.07));
          --w-liq-sombra: inset 0 1px .5px rgba(255,255,255,.32), inset 0 -.5px .5px rgba(255,255,255,.12), 0 0 0 .5px rgba(255,255,255,.12), 0 8px 24px rgba(0,0,0,.35);
          --w-grupo: rgba(0,0,0,.30); --w-grupo-linha: rgba(255,255,255,.08); }
  .wacos-liquido, .mw-controls-container, .mw-zoom-controls, .mw-compass {
    background-color: var(--w-liq-cor) !important; background-image: var(--w-liq-brilho) !important;
    backdrop-filter: blur(14px) saturate(190%) brightness(1.04) !important; -webkit-backdrop-filter: blur(14px) saturate(190%) brightness(1.04) !important;
    box-shadow: var(--w-liq-sombra) !important; }
  /* os botões do mapa viram cápsulas de vidro (tipo + localização, zoom) e a bússola, um círculo */
  /* sem overflow: hidden: o menu do tipo de mapa e o aviso da localização moram dentro da cápsula e abrem fora dela;
     cortado, o menu sumia e do contorno azul do foco sobrava só uma barra entre os botões */
  .mw-controls-container, .mw-zoom-controls { border-radius: 18px !important; }
  .mw-controls-container > button, .mw-zoom-controls > button { border-radius: 18px !important; background: transparent !important; backdrop-filter: none !important; -webkit-backdrop-filter: none !important; color: var(--w-fg) !important; }
  .mw-controls-container > button .sc-symbol, .mw-zoom-controls > button .sc-symbol { background-color: var(--w-fg) !important; }
  .mw-compass { border-radius: 50% !important; }
  html.wacos-golden { --w-gap: 0px; --w-card-gap: 8px; }
  /* o botão da lateral na linha dos semáforos (centro a 26 pt do topo da janela) */
  html.wacos-golden #wacos-side .w-topo { height: 46px; padding-top: 8px; }
  html.wacos-plano #wacos-side .w-topo { height: 44px; padding-top: 8px; }
  html.wacos-golden #wacos-side { border-radius: 0; box-shadow: .5px 0 0 var(--w-line); }

  /* o que saiu da página: a coluna de ícones, o botão dela, os links legais (vão para o rodapé da lateral) */
  #shell-nav, .nav-expand-button, .mw-legal-links { display: none !important; }
  html, body { user-select: none; -webkit-user-select: none; }
  input, textarea, [contenteditable] { user-select: text; -webkit-user-select: text; }
  ::-webkit-scrollbar { width: 8px; height: 8px; }
  ::-webkit-scrollbar-thumb { background: rgba(128,128,128,.4); border-radius: 4px; border: 2px solid transparent; background-clip: padding-box; }
  ::-webkit-scrollbar-track { background: transparent; }

  /* o cartão do site flutua ao lado da lateral, arredondado (macOS 27) */
  #shell-tray-card-container {
    left: calc(var(--w-gap) + var(--w-side) + var(--w-card-gap)) !important; top: var(--w-card-gap) !important;
    height: calc(100% - 2 * var(--w-card-gap)) !important; width: 420px !important; transition: left .25s ease;
  }
  html.wacos-sem-lateral #shell-tray-card-container { left: var(--w-card-gap) !important; top: calc(52px + var(--w-card-gap)) !important;
    height: calc(100% - 52px - 2 * var(--w-card-gap)) !important; }
  #shell-tray-card-container .mw-card { left: 0 !important; width: 100% !important; height: 100% !important; border-radius: 18px !important;
    overflow: hidden !important; box-shadow: var(--w-shadow) !important; }
  #shell-tray-card-container form.mw-search-header { position: absolute !important; opacity: 0 !important; pointer-events: none !important; height: 0 !important; overflow: hidden !important; }

  /* coluna de botões no alto à direita, como no Mac: tipo de mapa e localização, zoom, 3D, bússola */
  .mw-top-right-controls-container { top: 54px !important; right: 10px !important; }
  .mw-zoom-controls { top: 140px !important; bottom: auto !important; right: 10px !important; }
  .mw-top-right-controls-container .mw-compass { margin-top: 84px !important; }

  #wacos-side, #wacos-mini, #wacos-card, #wacos-tempo, #wacos-menu, #wacos-acoes {
    font: 13px/1.25 -apple-system, "SF Pro Text", "SF Pro", system-ui, "Segoe UI", sans-serif; color: var(--w-fg);
    -webkit-font-smoothing: antialiased; box-sizing: border-box; }
  #wacos-side *, #wacos-card *, #wacos-menu * { box-sizing: border-box; }
  .wacos-vidro { background: var(--w-glass); backdrop-filter: blur(40px) saturate(180%); -webkit-backdrop-filter: blur(40px) saturate(180%); box-shadow: var(--w-shadow); }
  .wacos-sym { display: inline-block; width: 16px; height: 16px; background: currentColor; -webkit-mask: center / contain no-repeat; mask: center / contain no-repeat; flex: none; }

  #wacos-side { position: fixed; z-index: 30; left: var(--w-gap); top: var(--w-gap); bottom: var(--w-gap); width: var(--w-side);
    border-radius: 18px; display: flex; flex-direction: column; transition: transform .28s cubic-bezier(.3,.7,.2,1), opacity .2s; }
  html.wacos-sem-lateral #wacos-side { transform: translateX(calc(-100% - 20px)); opacity: 0; pointer-events: none; }
  /* topo da lateral: os semáforos (centro a 26 pt) à esquerda e o botão da lateral à direita; a busca começa em 48 pt
     no Tahoe (lateral solta, macOS 26) e em 42 pt no Golden Gate (lateral colada, macOS 27) */
  #wacos-side .w-topo { height: 38px; flex: none; display: flex; align-items: flex-start; justify-content: flex-end; padding: 2px 9px 0; -webkit-app-region: drag; app-region: drag; }
  .w-botao { -webkit-app-region: no-drag; app-region: no-drag; width: 30px; height: 28px; border: 0; border-radius: 7px; background: transparent; color: var(--w-fg2);
    display: grid; place-items: center; cursor: default; padding: 0; }
  .w-botao:hover { background: var(--w-hover); color: var(--w-fg); }
  .w-botao .wacos-sym { width: 18px; height: 18px; }
  html.wacos-golden .w-botao.w-redondo { width: 36px; height: 36px; border-radius: 18px; color: var(--w-fg);
    background-color: var(--w-liq-cor); background-image: var(--w-liq-brilho); box-shadow: var(--w-liq-sombra);
    backdrop-filter: blur(14px) saturate(190%); -webkit-backdrop-filter: blur(14px) saturate(190%); }

  .w-busca { margin: 0 12px 10px; height: 34px; flex: none; border-radius: 17px; background: var(--w-field); display: flex; align-items: center; gap: 6px; padding: 0 10px; }
  .w-busca .wacos-sym { width: 14px; height: 14px; color: var(--w-fg2); }
  .w-busca input { flex: 1; min-width: 0; border: 0; outline: 0; background: transparent; color: var(--w-fg); font: inherit; font-size: 13px; padding: 0; }
  .w-busca input::placeholder { color: var(--w-fg2); }
  .w-busca .w-limpar { width: 16px; height: 16px; border: 0; padding: 0; background: transparent; color: var(--w-fg2); display: none; }
  .w-busca.w-tem .w-limpar { display: grid; place-items: center; }
  .w-busca:focus-within { box-shadow: 0 0 0 3px color-mix(in srgb, var(--w-acc) 45%, transparent); }

  .w-rolagem { flex: 1; overflow: auto; padding: 0 10px 8px; }
  .w-secao { margin: 12px 8px 4px; font-size: 11px; font-weight: 600; color: var(--w-fg2); letter-spacing: .01em; }
  .w-item { display: flex; align-items: center; gap: 9px; height: 30px; padding: 0 8px; border-radius: 8px; cursor: default; white-space: nowrap; }
  .w-item:hover { background: var(--w-hover); }
  .w-item.w-sel { background: var(--w-sel); }
  .w-item .wacos-sym { width: 17px; height: 17px; color: var(--w-acc); }
  html.wacos-tahoe .w-item .wacos-sym { color: var(--w-fg2); }
  .w-item .w-txt { overflow: hidden; text-overflow: ellipsis; }
  .w-lugar { height: 44px; }
  .w-lugar .w-bola { width: 28px; height: 28px; border-radius: 14px; background: #ff3b30; color: #fff; display: grid; place-items: center; flex: none; }
  .w-lugar .w-bola .wacos-sym { color: #fff; width: 14px; height: 14px; }
  .w-lugar .w-sub { font-size: 11px; color: var(--w-fg2); overflow: hidden; text-overflow: ellipsis; }
  .w-link { margin: 4px 8px; color: var(--w-acc); cursor: default; font-size: 13px; }
  .w-vazio { margin: 2px 8px; color: var(--w-fg2); font-size: 12px; }
  .w-rodape { flex: none; padding: 10px 18px 14px; font-size: 11px; color: var(--w-fg2); cursor: default; }
  .w-rodape:hover { color: var(--w-fg); }

  #wacos-mini { position: fixed; z-index: 30; top: 8px; left: ${C.luzes && !C.dir ? 84 : 10}px; display: none; -webkit-app-region: no-drag; }
  html.wacos-sem-lateral #wacos-mini { display: block; }
  #wacos-mini .w-botao { width: 36px; height: 36px; border-radius: 18px; color: var(--w-fg); }
  #wacos-arrasto { position: fixed; z-index: 29; top: 0; left: 0; right: 60px; height: 44px; display: none; -webkit-app-region: drag; app-region: drag; }
  html.wacos-sem-lateral #wacos-arrasto { display: ${C.luzes ? 'block' : 'none'}; }

  #wacos-card { position: fixed; z-index: 1000; left: calc(var(--w-gap) + var(--w-side) + var(--w-card-gap)); top: var(--w-card-gap); bottom: var(--w-card-gap); width: 420px;
    border-radius: 18px; display: none; flex-direction: column; overflow: hidden; }
  #wacos-card.w-aberto { display: flex; }
  /* com a nossa lista aberta, o cartão do site sai de trás dela */
  html.wacos-lista #shell-tray-card-container { visibility: hidden !important; }
  #wacos-card h2 { font-size: 22px; font-weight: 700; margin: 18px 52px 10px 18px; }
  #wacos-card .w-fechar { position: absolute; right: 16px; top: 16px; width: 30px; height: 30px; border-radius: 15px; background: var(--w-field); color: var(--w-fg); }
  #wacos-card .w-fechar .wacos-sym { width: 12px; height: 12px; }
  #wacos-card .w-rolagem { padding: 0 10px 14px; }

  #wacos-acoes { position: absolute; z-index: 5; left: 50%; bottom: 14px; transform: translateX(-50%); display: none; gap: 4px; padding: 4px; border-radius: 22px; }
  #wacos-acoes.w-aberto { display: flex; }
  #wacos-acoes .w-botao { width: 38px; height: 34px; border-radius: 17px; color: var(--w-fg); }
  #wacos-acoes .w-botao.w-ligado { color: var(--w-acc); }

  #wacos-tempo { position: fixed; z-index: 20; right: 10px; bottom: 10px; border-radius: 12px; padding: 6px 10px 5px; display: none; cursor: default; text-align: left; }
  #wacos-tempo.w-aberto { display: block; }
  #wacos-tempo .w-t { display: flex; align-items: center; gap: 5px; font-size: 17px; font-weight: 600; }
  #wacos-tempo svg { width: 20px; height: 20px; }
  #wacos-tempo .w-aqi { font-size: 10px; font-weight: 600; color: var(--w-fg2); display: flex; align-items: center; gap: 4px; }
  #wacos-tempo .w-aqi i { width: 6px; height: 6px; border-radius: 3px; display: inline-block; }

  /* sugestões enquanto digita: no lugar da lista da lateral (o cartão do site sai de vista) */
  #w-sugestoes { flex: 1; overflow: auto; padding: 0 10px 8px; display: none; }
  html.wacos-sugerindo #w-sugestoes { display: block; }
  html.wacos-sugerindo #wacos-side .w-rolagem { display: none; }
  html.wacos-sugerindo #shell-tray-card-container { visibility: hidden !important; }
  .w-sug { display: flex; align-items: center; gap: 10px; min-height: 44px; padding: 4px 8px; border-radius: 8px; cursor: default; }
  .w-sug:hover, .w-sug.w-sel { background: var(--w-sel); }
  .w-ic { width: 28px; height: 28px; border-radius: 14px; flex: none; display: grid; place-items: center; overflow: hidden; background: var(--w-field); color: var(--w-fg2); }
  .w-ic img { width: 28px; height: 28px; display: block; }
  .w-ic .wacos-sym { width: 13px; height: 13px; }
  .w-col { min-width: 0; flex: 1; }
  .w-t1 { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .w-t2 { font-size: 11px; color: var(--w-fg2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .w-lugar .w-bola.w-img { background: transparent; }
  .w-lugar .w-bola img { width: 28px; height: 28px; border-radius: 14px; display: block; }

  /* a conta, no alto da coluna de botões (macOS 26/27) */
  #wacos-conta { position: fixed; z-index: 20; top: 10px; right: ${C.luzes && C.dir ? 94 : 10}px; width: 36px; height: 36px; border-radius: 18px; border: 0; padding: 0;
    display: grid; place-items: center; color: var(--w-fg2); cursor: default; overflow: hidden; }
  #wacos-conta .wacos-sym { width: 17px; height: 17px; }
  #wacos-conta img { width: 30px; height: 30px; border-radius: 15px; object-fit: cover; display: block; }
  #wacos-conta:hover { color: var(--w-fg); }

  #wacos-perfil { position: fixed; z-index: 1002; top: 10px; right: ${C.luzes && C.dir ? 138 : 54}px; width: 256px; border-radius: 26px; padding: 22px 14px 14px;
    display: none; flex-direction: column; align-items: center; transform-origin: top right; }
  #wacos-perfil.w-aberto { display: flex; animation: w-abre .18s cubic-bezier(.3,.7,.2,1); }
  @keyframes w-abre { from { opacity: 0; transform: scale(.92); } to { opacity: 1; transform: none; } }
  #wacos-perfil .w-foto { width: 84px; height: 84px; border-radius: 42px; object-fit: cover; display: block; box-shadow: 0 0 0 .5px rgba(0,0,0,.2); }
  #wacos-perfil .w-semfoto { width: 84px; height: 84px; border-radius: 42px; background: linear-gradient(180deg, #a9aab0, #85868c); color: #fff; display: grid; place-items: center; }
  #wacos-perfil .w-semfoto .wacos-sym { width: 44px; height: 44px; }
  #wacos-perfil .w-nome { margin-top: 12px; font-size: 19px; font-weight: 700; text-align: center; }
  #wacos-perfil .w-mail { margin-top: 2px; font-size: 11px; color: var(--w-fg2); text-align: center; max-width: 100%; overflow: hidden; text-overflow: ellipsis; }
  .w-grupo { width: 100%; margin-top: 20px; border-radius: 16px; background: var(--w-grupo); overflow: hidden; }
  .w-linha { display: flex; align-items: center; gap: 10px; height: 44px; padding: 0 12px; cursor: default; position: relative; }
  .w-linha + .w-linha::before { content: ''; position: absolute; top: 0; left: 48px; right: 0; height: .5px; background: var(--w-grupo-linha); }
  .w-linha:hover { background: var(--w-hover); }
  .w-linha .w-ic2 { width: 26px; height: 26px; border-radius: 13px; display: grid; place-items: center; color: #fff; flex: none; }
  .w-linha .w-ic2 .wacos-sym, .w-linha .w-ic2 svg { width: 14px; height: 14px; }
  .w-linha .w-txt { flex: 1; font-size: 13px; font-weight: 500; }
  .w-linha .w-seta { width: 9px; height: 13px; color: var(--w-fg2); }

  /* Ajustes (cartão) */
  .w-campo { margin: 4px 8px 14px; }
  .w-campo .w-rot { font-size: 11px; font-weight: 600; color: var(--w-fg2); margin: 0 4px 6px; }
  .w-seg { display: flex; padding: 2px; border-radius: 9px; background: var(--w-field); }
  .w-seg div { flex: 1; text-align: center; padding: 5px 0; border-radius: 7px; cursor: default; font-size: 12px; }
  .w-seg div.w-on { background: #fff; box-shadow: 0 1px 3px rgba(0,0,0,.18); font-weight: 600; }
  @media (prefers-color-scheme: dark) { .w-seg div.w-on { background: rgba(255,255,255,.22); } }
  body.mw-dark .w-seg div.w-on { background: rgba(255,255,255,.22); }
  .w-chave { display: flex; align-items: center; justify-content: space-between; padding: 8px 4px; }
  .w-sw { width: 38px; height: 22px; border-radius: 11px; background: var(--w-field); position: relative; transition: background .15s; cursor: default; }
  .w-sw::after { content: ''; position: absolute; top: 2px; left: 2px; width: 18px; height: 18px; border-radius: 9px; background: #fff; box-shadow: 0 1px 2px rgba(0,0,0,.3); transition: transform .15s; }
  .w-sw.w-on { background: #34c759; }
  .w-sw.w-on::after { transform: translateX(16px); }

  #wacos-menu { position: fixed; z-index: 1001; min-width: 150px; padding: 5px; border-radius: 10px; display: none; }
  #wacos-menu.w-aberto { display: block; }
  #wacos-menu div { padding: 4px 10px; border-radius: 5px; cursor: default; }
  #wacos-menu div:hover { background: var(--w-acc); color: #fff; }
  `;

  // ------------------------------------------------------------------ dados (localStorage do perfil do app)
  const CH = 'wacos-mapas';
  // modo foto (--foto): Recentes de exemplo (lugares famosos), nunca os da pessoa, e nada é gravado
  const EXEMPLO = { recentes: [
    { n: 'Apple Park', u: '/search?query=Apple%20Park', c: '#8e8e93' },
    { n: 'Golden Gate Bridge', u: '/search?query=Golden%20Gate%20Bridge', c: '#ff3b30' },
    { n: 'Ferry Building', u: '/search?query=Ferry%20Building%20San%20Francisco', c: '#ff9500' },
    { n: 'Golden Gate Park', u: '/search?query=Golden%20Gate%20Park', c: '#34c759' },
  ], fixados: [], salvos: [], lateral: true };
  const ler = () => {
    if (C.exemplo) return JSON.parse(JSON.stringify(EXEMPLO));
    let d;
    try { d = Object.assign({ recentes: [], fixados: [], salvos: [], lateral: true }, JSON.parse(localStorage.getItem(CH) || '{}')); } catch (e) { d = { recentes: [], fixados: [], salvos: [], lateral: true }; }
    // versões antigas gravavam o título da página inicial ("Apple Maps: Directions...") como lugar
    for (const k of ['recentes', 'fixados', 'salvos']) d[k] = d[k].filter((v) => v && v.n && !/^apple maps\b/i.test(v.n));
    for (const k of ['recentes', 'fixados', 'salvos']) for (const v of d[k]) v.n = semSufixo(v.n);
    return d;
  };
  const gravar = (d) => { if (C.exemplo) return; try { localStorage.setItem(CH, JSON.stringify(d)); } catch (e) {} };
  // "New York, NY, United States - Map & Directions": o sufixo do título do site não é do nome
  const semSufixo = (t) => String(t).replace(/\s*[-–]\s*Map & Directions\s*$/i, '').trim();
  const lugarAtual = () => {
    if (!/^\/place/.test(location.pathname)) return null;
    let n = (new URLSearchParams(location.search).get('name') || (document.title || '').replace(/\s*[-–|]\s*Apple Maps\s*$/i, '').replace(/\s+in\s+[^,]+,.*$/, '')).trim();
    // logo depois do clique a página do lugar ainda tem o título da anterior ("Search", "Guides")
    n = semSufixo(n);
    if (!n || /^apple maps\b/i.test(n) || /^(search|guides|directions|maps)$/i.test(n)) return null;
    return { n, u: location.pathname + location.search };
  };

  // ------------------------------------------------------------------ montagem
  const el = (tag, cls, html) => { const e = document.createElement(tag); if (cls) e.className = cls; if (html != null) e.innerHTML = html; return e; };
  // os arquivos do site têm pontos no nome (sidebar.left.svg), as classes têm hífens
  const symUrl = (n) => `url(${SYM}${n.replace(/-/g, '.')}.svg)`;
  const sym = (n) => `<span class="wacos-sym" style="-webkit-mask-image:${symUrl(n)};mask-image:${symUrl(n)}"></span>`;
  const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
  const q = (s) => document.querySelector(s);
  const espera = (ms) => new Promise((r) => setTimeout(r, ms));
  let lado, busca, rolagem, cartao, acoes, tempo, menu, perfil;

  // bolinha do lugar: o ícone da categoria da Apple (guardado como data:) ou a cor da categoria do mapa
  const bola = (p, cor, glifo) => p && p.ic
    ? `<span class="w-bola w-img"><img src="${esc(p.ic)}" alt=""></span>`
    : `<span class="w-bola" style="background:${esc((p && p.c) || cor)}">${sym(glifo)}</span>`;

  const desenharLista = () => {
    const d = ler();
    rolagem.innerHTML = '';
    rolagem.append(el('div', 'w-secao', esc(T('Lugares', 'Places'))));
    const item = (icone, txt, fn) => { const i = el('div', 'w-item', sym(icone) + `<span class="w-txt">${esc(txt)}</span>`); i.onclick = fn; rolagem.append(i); return i; };
    item('pin', T('Fixados', 'Pinned'), () => abrirLista('fixados'));
    item('mappin-and-ellipse', T('Lugares Salvos', 'Saved Places'), () => abrirLista('salvos'));
    item('book', T('Guias', 'Guides'), () => { fecharCartao(); clicar('.guides-button'); }).dataset.rota = 'guides';
    item('point-fill-topleft-down-curvedto-point-fill-bottomright-up', T('Rotas', 'Routes'), () => { fecharCartao(); clicar('.directions-button'); }).dataset.rota = 'directions';
    if (d.recentes.length) {
      rolagem.append(el('div', 'w-secao', esc(T('Recentes', 'Recents'))));
      for (const r of d.recentes.slice(0, 8)) {
        const i = el('div', 'w-item w-lugar', `${bola(r, '#ff3b30', 'pin-point-of-interest-fill')}<span class="w-txt">${esc(r.n)}</span>`);
        i.onclick = () => { location.href = r.u; };
        rolagem.append(i);
      }
      const l = el('div', 'w-link', esc(T('Limpar Recentes', 'Clear Recents')));
      l.onclick = () => { const d2 = ler(); d2.recentes = []; gravar(d2); desenharLista(); };
      rolagem.append(l);
    }
  };

  const abrirLista = (qual) => {
    const d = ler();
    const titulo = qual === 'fixados' ? T('Fixados', 'Pinned') : T('Lugares Salvos', 'Saved Places');
    cartao.innerHTML = `<h2>${esc(titulo)}</h2>`;
    const f = el('button', 'w-botao w-fechar', sym('xmark'));
    f.onclick = fecharCartao;
    cartao.append(f);
    const r = el('div', 'w-rolagem');
    const lista = d[qual] || [];
    if (!lista.length) r.append(el('div', 'w-vazio', esc(qual === 'fixados' ? T('Fixe um lugar no cartão dele para vê-lo aqui.', 'Pin a place from its card to see it here.') : T('Salve um lugar no cartão dele para vê-lo aqui.', 'Save a place from its card to see it here.'))));
    for (const p of lista) {
      const i = el('div', 'w-item w-lugar', `${bola(p, qual === 'fixados' ? '#ff9500' : '#0a84ff', qual === 'fixados' ? 'pin' : 'star-fill')}<span class="w-txt">${esc(p.n)}</span>`);
      i.onclick = () => { location.href = p.u; };
      r.append(i);
    }
    cartao.append(r);
    cartao.classList.add('w-aberto');
    document.documentElement.classList.add('wacos-lista');
  };
  const fecharCartao = () => { if (cartao) cartao.classList.remove('w-aberto'); document.documentElement.classList.remove('wacos-lista'); };
  const clicar = (s) => { const b = q(s); if (b) b.click(); };

  const lateral = (on) => {
    const d = ler();
    d.lateral = on === undefined ? !d.lateral : on;
    gravar(d);
    document.documentElement.classList.toggle('wacos-sem-lateral', !d.lateral);
    if (!d.lateral) fecharCartao();
  };

  const buscar = async (t) => {
    if (!t) return;
    parar();
    fecharCartao();
    let i = q('form.mw-search-header input');
    if (!i) { clicar('.search-button'); await espera(350); i = q('form.mw-search-header input'); }
    if (!i) { location.href = '/search?query=' + encodeURIComponent(t); return; }
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(i, t);
    i.dispatchEvent(new Event('input', { bubbles: true }));
    await espera(30);
    if (i.form && i.form.requestSubmit) i.form.requestSubmit();
  };

  // ------------------------------------------------------------------ sugestões enquanto digita
  // o texto vai para o campo (escondido) do site; a lista do autocompletar dele (ul.mw-search-list) aparece na lateral
  let sugAssin = '', sugSel = -1, sugTimer = 0, sugLista = null, arte = null;
  const parar = () => { document.documentElement.classList.remove('wacos-sugerindo'); sugAssin = ''; sugSel = -1; };
  const linhasDoSite = () => [...document.querySelectorAll('ul.mw-search-list li')];
  const digitar = async (t) => {
    if (!t) { parar(); return; }
    fecharCartao();
    document.documentElement.classList.add('wacos-sugerindo');
    let i = q('form.mw-search-header input');
    if (!i) { clicar('.search-button'); await espera(300); i = q('form.mw-search-header input'); }
    if (!i) return;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(i, t);
    i.dispatchEvent(new Event('input', { bubbles: true }));
  };
  const desenharSugestoes = () => {
    if (!sugLista || !document.documentElement.classList.contains('wacos-sugerindo')) return;
    const lis = linhasDoSite();
    const assin = lis.map((li) => li.textContent).join('|');
    if (assin === sugAssin) return;
    sugAssin = assin; sugSel = -1;
    sugLista.innerHTML = '';
    lis.forEach((li, k) => {
      const t1 = ((li.querySelector('.mw-headline') || li).textContent || '').trim();
      const t2 = ((li.querySelector('.mw-subheadline') || {}).textContent || '').trim();
      const img = li.querySelector('img');
      const src = img && (img.currentSrc || img.src);
      const row = el('div', 'w-sug', `<span class="w-ic">${src ? `<img src="${esc(src)}" alt="">` : sym('magnifyingglass-semibold')}</span><span class="w-col"><div class="w-t1">${esc(t1)}</div>${t2 ? `<div class="w-t2">${esc(t2)}</div>` : ''}</span>`);
      row.onmousedown = (e) => e.preventDefault(); // o campo continua com o foco
      row.onclick = () => escolher(k);
      sugLista.append(row);
    });
  };
  const escolher = (k) => {
    const li = linhasDoSite()[k]; if (!li) return;
    const img = li.querySelector('img');
    arte = { n: ((li.querySelector('.mw-headline') || li).textContent || '').trim(), src: img && (img.currentSrc || img.src), t: Date.now() };
    parar();
    busca.querySelector('input').blur();
    (li.querySelector('.mw-search-autocomplete-result-item') || li).click();
  };
  const marcarSugestao = (d) => {
    const rows = sugLista ? [...sugLista.children] : [];
    if (!rows.length) return false;
    sugSel = Math.max(-1, Math.min(rows.length - 1, sugSel + d));
    rows.forEach((r, k) => r.classList.toggle('w-sel', k === sugSel));
    if (sugSel >= 0) rows[sugSel].scrollIntoView({ block: 'nearest' });
    return true;
  };

  // o cartão do perfil (o da conta Apple no Mac): foto, nome e e-mail da conta do Windows, Relatórios e Ajustes
  const ENGRENAGEM = (() => {
    let d = '';
    for (let k = 0; k < 8; k++) {
      const a = k * Math.PI / 4, b = a + 0.22, c = a + Math.PI / 4 - 0.22;
      const p = (r, t) => (8 + r * Math.cos(t)).toFixed(2) + ' ' + (8 + r * Math.sin(t)).toFixed(2);
      d += (k ? 'L' : 'M') + p(7.6, a - 0.22) + 'L' + p(7.6, b) + 'L' + p(5.6, b + 0.12) + 'L' + p(5.6, c - 0.12) + 'L' + p(7.6, c);
    }
    return `<svg viewBox="0 0 16 16"><path fill="currentColor" fill-rule="evenodd" d="${d}Z M8 5.4a2.6 2.6 0 1 0 0 5.2a2.6 2.6 0 1 0 0-5.2z"/></svg>`;
  })();
  const SETA = `<svg class="w-seta" viewBox="0 0 9 14"><path d="M1.5 1.5L7 7l-5.5 5.5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
  const abrirPerfil = () => {
    const c = C.conta || {};
    perfil.innerHTML = (c.foto ? `<img class="w-foto" src="${esc(c.foto)}" alt="">` : `<div class="w-semfoto">${sym('person-fill')}</div>`) +
      `<div class="w-nome">${esc(c.nome || '')}</div>` + (c.email ? `<div class="w-mail">${esc(c.email)}</div>` : '');
    const g = el('div', 'w-grupo');
    const linha = (cor, icone, txt, fn) => { const l = el('div', 'w-linha', `<span class="w-ic2" style="background:${cor}">${icone}</span><span class="w-txt">${esc(txt)}</span>${SETA}`); l.onclick = () => { perfil.classList.remove('w-aberto'); fn(); }; g.append(l); };
    linha('#ff453a', sym('exclamationmark-bubble-fill'), T('Relatórios', 'Reports'), () => window.open('https://www.apple.com/feedback/maps.html', '_blank'));
    linha('#8e8e93', ENGRENAGEM, T('Ajustes', 'Settings'), abrirAjustes);
    perfil.append(g);
    perfil.classList.add('w-aberto');
  };
  const abrirAjustes = () => {
    lateral(true);
    const d = ler();
    cartao.innerHTML = `<h2>${esc(T('Ajustes', 'Settings'))}</h2>`;
    const f = el('button', 'w-botao w-fechar', sym('xmark')); f.onclick = fecharCartao; cartao.append(f);
    const r = el('div', 'w-rolagem');
    // tipo de mapa: os nomes do próprio site (a língua dele)
    const nomes = [...document.querySelectorAll('.mw-map-type-label')].map((e) => e.textContent.trim());
    const rotulos = nomes.length === 3 ? nomes : ['Standard', 'Hybrid', 'Satellite'];
    const m = (new URLSearchParams(location.search).get('map') || '');
    const atual = m === 'hybrid' ? 1 : m === 'satellite' ? 2 : (() => { const ins = document.querySelectorAll('.mw-map-type-button input'); for (let i = 0; i < ins.length; i++) if (ins[i].checked) return i; return 0; })();
    const campo = el('div', 'w-campo', `<div class="w-rot">${esc(T('Tipo de Mapa', 'Map Type'))}</div>`);
    const seg = el('div', 'w-seg');
    rotulos.forEach((n, i) => { const o = el('div', i === atual ? 'w-on' : '', esc(n)); o.onclick = () => { window.wacos.tipo(i); [...seg.children].forEach((x, k) => x.classList.toggle('w-on', k === i)); }; seg.append(o); });
    campo.append(seg); r.append(campo);
    const ch = el('div', 'w-campo');
    const linhaChave = (txt, on, fn) => { const l = el('div', 'w-chave', `<span>${esc(txt)}</span>`); const sw = el('div', 'w-sw' + (on ? ' w-on' : '')); sw.onclick = () => { sw.classList.toggle('w-on'); fn(sw.classList.contains('w-on')); }; l.append(sw); ch.append(l); };
    linhaChave(T('Mostrar o Tempo', 'Show Weather'), d.tempo !== false, (on) => { const d2 = ler(); d2.tempo = on; gravar(d2); C.semTempo = !on; tempo.classList.toggle('w-aberto', on && !!tempo.innerHTML); if (on) { tempoEm.t = 0; tempoDoMapa(); } });
    r.append(ch);
    const lim = el('div', 'w-link', esc(T('Limpar Recentes', 'Clear Recents')));
    lim.onclick = () => { const d2 = ler(); d2.recentes = []; gravar(d2); desenharLista(); };
    r.append(lim);
    cartao.append(r);
    cartao.classList.add('w-aberto');
    document.documentElement.classList.add('wacos-lista');
  };

  const montar = () => {
    if (!document.body || document.getElementById('wacos-side')) return;
    const st = el('style'); st.id = 'wacos-css'; st.textContent = css; (document.head || document.documentElement).append(st);
    const html = document.documentElement;
    html.classList.add('wacos-' + C.modo);
    if (!ler().lateral) html.classList.add('wacos-sem-lateral');

    lado = el('div', 'wacos-vidro'); lado.id = 'wacos-side';
    const topo = el('div', 'w-topo');
    const bt = el('button', 'w-botao w-redondo', sym('sidebar-left')); bt.title = T('Ocultar Barra Lateral', 'Hide Sidebar'); bt.onclick = () => lateral(false);
    topo.append(bt);
    busca = el('div', 'w-busca', sym('magnifyingglass-semibold') + `<input type="text" spellcheck="false" placeholder="${esc(T('Buscar no Mapas', 'Search Maps'))}"><button class="w-limpar">${sym('xmark-circle-fill')}</button>`);
    const inp = busca.querySelector('input');
    inp.addEventListener('input', () => {
      busca.classList.toggle('w-tem', !!inp.value);
      clearTimeout(sugTimer);
      sugTimer = setTimeout(() => digitar(inp.value.trim()), 120);
    });
    inp.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { if (marcarSugestao(e.key === 'ArrowDown' ? 1 : -1)) e.preventDefault(); }
      if (e.key === 'Enter') { e.preventDefault(); if (sugSel >= 0) escolher(sugSel); else buscar(inp.value.trim()); }
      if (e.key === 'Escape') { inp.value = ''; busca.classList.remove('w-tem'); parar(); inp.blur(); }
    });
    inp.addEventListener('blur', () => setTimeout(parar, 150));
    busca.querySelector('.w-limpar').onmousedown = (e) => e.preventDefault();
    busca.querySelector('.w-limpar').onclick = () => { inp.value = ''; busca.classList.remove('w-tem'); parar(); if (/^\/search/.test(location.pathname)) clicar('.mw-card .mw-close'); inp.focus(); };
    sugLista = el('div'); sugLista.id = 'w-sugestoes';
    rolagem = el('div', 'w-rolagem');
    const rod = el('div', 'w-rodape', esc(T('Termos e Condições', 'Terms & Conditions')) + ' ›');
    rod.onclick = () => { const r = rod.getBoundingClientRect(); abrirMenu(r.left + 18, r.top); };
    lado.append(topo, busca, sugLista, rolagem, rod);

    const mini = el('div', 'wacos-liquido'); mini.id = 'wacos-mini'; mini.style.borderRadius = '18px';
    const bm = el('button', 'w-botao', sym('sidebar-left')); bm.title = T('Mostrar Barra Lateral', 'Show Sidebar'); bm.onclick = () => lateral(true);
    mini.append(bm);
    const arr = el('div'); arr.id = 'wacos-arrasto';

    cartao = el('div', 'wacos-vidro'); cartao.id = 'wacos-card';
    tempo = el('div', 'wacos-liquido'); tempo.id = 'wacos-tempo';
    menu = el('div', 'wacos-vidro'); menu.id = 'wacos-menu';
    document.addEventListener('mousedown', (e) => { if (!menu.contains(e.target)) menu.classList.remove('w-aberto'); }, true);
    const foto = C.conta && C.conta.foto;
    const conta = el('button', 'wacos-liquido', foto ? `<img src="${esc(foto)}" alt="">` : sym('person-fill')); conta.id = 'wacos-conta'; conta.title = T('Conta', 'Account');
    perfil = el('div', 'wacos-liquido'); perfil.id = 'wacos-perfil';
    conta.onclick = (e) => { e.stopPropagation(); perfil.classList.contains('w-aberto') ? perfil.classList.remove('w-aberto') : abrirPerfil(); };
    document.addEventListener('mousedown', (e) => { if (!perfil.contains(e.target) && !conta.contains(e.target)) perfil.classList.remove('w-aberto'); }, true);
    document.body.append(arr, lado, mini, cartao, tempo, conta, perfil, menu);
    desenharLista();
  };

  // links legais do site (escondidos), no menu do rodapé
  const abrirMenu = (x, y) => {
    menu.innerHTML = '';
    const vistos = new Set();
    for (const a of document.querySelectorAll('.mw-legal-links a')) {
      const nome = a.textContent.trim();
      if (!nome || vistos.has(nome)) continue;
      vistos.add(nome);
      const d = el('div', '', esc(nome));
      d.onclick = () => { menu.classList.remove('w-aberto'); a.click(); };
      menu.append(d);
    }
    if (!menu.children.length) return;
    menu.classList.add('w-aberto');
    menu.style.left = Math.max(8, x - 20) + 'px';
    menu.style.top = Math.max(8, y - menu.offsetHeight - 8) + 'px';
  };

  // fixar / salvar / compartilhar no cartão de um lugar (o "+ ☆ ⋯" do Mac)
  const acoesDoLugar = () => {
    const p = lugarAtual();
    // os cartões ficam empilhados (a busca embaixo, o lugar por cima): o último é o que aparece
    const cards = document.querySelectorAll('#shell-tray-card-container .mw-card');
    const card = cards[cards.length - 1];
    if (!p || !card) { if (acoes) acoes.classList.remove('w-aberto'); return; }
    if (!acoes || !card.contains(acoes)) {
      acoes = el('div', 'wacos-liquido'); acoes.id = 'wacos-acoes';
      const b = (n, k, titulo) => { const x = el('button', 'w-botao', sym(n)); x.dataset.k = k; x.title = titulo; acoes.append(x); return x; };
      b('pin', 'fixados', T('Fixar', 'Pin'));
      b('star', 'salvos', T('Salvar', 'Save'));
      acoes.onclick = (e) => {
        const x = e.target.closest('button'); if (!x) return;
        const lp = lugarAtual(); if (!lp) return;
        const d = ler(); const l = d[x.dataset.k];
        const i = l.findIndex((v) => v.n === lp.n);
        const rec = d.recentes.find((v) => v.n === lp.n);
        if (i >= 0) l.splice(i, 1); else l.unshift(Object.assign({}, lp, rec ? { ic: rec.ic, c: rec.c } : {}));
        gravar(d); marcar();
      };
      card.append(acoes);
    }
    acoes.classList.add('w-aberto');
    marcar();
  };
  const marcar = () => {
    const p = lugarAtual(); if (!acoes || !p) return;
    const d = ler();
    for (const x of acoes.querySelectorAll('button')) {
      const k = x.dataset.k;
      const on = d[k].some((v) => v.n === p.n);
      x.classList.toggle('w-ligado', on);
      const u = symUrl(k === 'fixados' ? 'pin' : (on ? 'star-fill' : 'star'));
      const m = x.querySelector('.wacos-sym'); m.style.webkitMaskImage = u; m.style.maskImage = u;
    }
  };

  const norm = (t) => (t || '').toLowerCase().normalize('NFD').replace(/[\u0300-\u036f]/g, '').replace(/[^a-z0-9]+/g, ' ').trim();
  const parecido = (a, b) => { const x = norm(a), y = norm(b); return !!x && !!y && (x === y || x.includes(y) || y.includes(x)); };
  const paraData = async (src) => {
    try {
      const b = await (await fetch(src)).blob();
      if (b.size > 60000) return null;
      return await new Promise((r) => { const f = new FileReader(); f.onload = () => r(f.result); f.onerror = () => r(null); f.readAsDataURL(b); });
    } catch (e) { return null; }
  };
  // grava ícone/cor do lugar nos recentes, fixados e salvos (soSeFalta: não troca o que já tem)
  const atualizarLugar = (n, extra, soSeFalta) => {
    const d = ler(); let mudou = false;
    for (const k of ['recentes', 'fixados', 'salvos']) for (const v of d[k]) {
      if (v.n !== n) continue;
      for (const [kk, vv] of Object.entries(extra)) if (vv && (!soSeFalta || !v[kk]) && v[kk] !== vv) { v[kk] = vv; mudou = true; }
    }
    if (mudou) { gravar(d); if (rolagem) desenharLista(); }
  };

  // recentes: cada lugar aberto
  let ultimoLugar = '';
  const vigiar = () => {
    montar();
    const p = lugarAtual();
    const chave = p ? p.u : '';
    if (chave !== ultimoLugar) {
      ultimoLugar = chave;
      if (p) {
        const d = ler();
        const velho = d.recentes.find((v) => v.n === p.n) || {};
        d.recentes = [Object.assign({ ic: velho.ic, c: velho.c }, p)].concat(d.recentes.filter((v) => v.n !== p.n)).slice(0, 12);
        gravar(d);
        if (rolagem) desenharLista();
        // veio de uma sugestão: o ícone dela (o endereço do CDN tem chave que vence; guarda a imagem)
        const a = arte;
        if (a && Date.now() - a.t > 20000) arte = null;
        else if (a && a.src && parecido(a.n, p.n)) { arte = null; paraData(a.src).then((ic) => atualizarLugar(p.n, { ic })); }
      }
    }
    // a cor da categoria vem do marcador selecionado no mapa (chega um pouco depois da página)
    if (p) {
      const m = window.mapkit && mapkit.maps && mapkit.maps[0];
      const sel = m && m.selectedAnnotation;
      if (sel && sel.color && parecido(sel.title || '', p.n)) atualizarLugar(p.n, { c: sel.color }, true);
    }
    acoesDoLugar();
    tempoDoMapa();
    // o item da página aberta fica marcado (Guias, Rotas), como a seleção da lateral do Mac
    if (rolagem) for (const i of rolagem.querySelectorAll('[data-rota]')) i.classList.toggle('w-sel', location.pathname.startsWith('/' + i.dataset.rota));
    // a busca da lateral mostra o que está buscado no site (busca aberta por link, voltar)
    const si = q('form.mw-search-header input'), mi = busca && busca.querySelector('input');
    if (mi && document.activeElement !== mi) {
      const v = si ? si.value : (new URLSearchParams(location.search).get('query') || '');
      if (/^\/search/.test(location.pathname) || !v) { if (mi.value !== v) { mi.value = v; busca.classList.toggle('w-tem', !!v); } }
    }
  };

  // ------------------------------------------------------------------ tempo no canto (Open-Meteo, centro do mapa)
  let tempoEm = { lat: 999, lon: 999, t: 0 };
  const icone = (code, dia) => {
    const sol = '<circle cx="12" cy="12" r="4.2" fill="#ffcc00"/><g stroke="#ffcc00" stroke-width="1.8" stroke-linecap="round">' + [0, 45, 90, 135, 180, 225, 270, 315].map((a) => `<line x1="12" y1="2.6" x2="12" y2="5" transform="rotate(${a} 12 12)"/>`).join('') + '</g>';
    const lua = '<path d="M15.5 3.5a8 8 0 1 0 5 13.2A7 7 0 0 1 15.5 3.5z" fill="#d6d6e0"/>';
    const nuvem = (y, c) => `<path d="M7 ${19 + y}h10a4 4 0 0 0 .4-8 5.5 5.5 0 0 0-10.6 1.3A3.4 3.4 0 0 0 7 ${19 + y}z" fill="${c}"/>`;
    const chuva = '<g stroke="#5ac8fa" stroke-width="1.6" stroke-linecap="round"><line x1="8" y1="20" x2="7" y2="23"/><line x1="12" y1="20" x2="11" y2="23"/><line x1="16" y1="20" x2="15" y2="23"/></g>';
    let s;
    if (code <= 1) s = dia ? sol : lua;
    else if (code <= 3) s = `<g transform="translate(-3 -3) scale(.8)">${dia ? sol : lua}</g>` + nuvem(0, 'currentColor');
    else if (code >= 51 && code <= 67 || code >= 80 && code <= 82) s = nuvem(-4, 'currentColor') + chuva;
    else if (code >= 95) s = nuvem(-4, 'currentColor') + '<path d="M12 16l-2 4h2.4l-1.4 3.5 4-5h-2.4l1.4-2.5z" fill="#ffcc00"/>';
    else if (code >= 71 && code <= 86) s = nuvem(-4, 'currentColor') + '<g fill="#fff"><circle cx="8" cy="21" r="1.1"/><circle cx="12" cy="22" r="1.1"/><circle cx="16" cy="21" r="1.1"/></g>';
    else s = nuvem(0, 'currentColor');
    return `<svg viewBox="0 0 24 24">${s}</svg>`;
  };
  const corAqi = (v) => v <= 50 ? '#30d158' : v <= 100 ? '#ffd60a' : v <= 150 ? '#ff9f0a' : v <= 200 ? '#ff453a' : '#bf5af2';
  const tempoDoMapa = async () => {
    if (!tempo || C.semTempo || ler().tempo === false) return;
    const m = window.mapkit && mapkit.maps && mapkit.maps[0];
    if (!m || !m.center) return;
    const lat = m.center.latitude, lon = m.center.longitude, agora = Date.now();
    if (Math.abs(lat - tempoEm.lat) < 0.15 && Math.abs(lon - tempoEm.lon) < 0.15 && agora - tempoEm.t < 15 * 60000) return;
    tempoEm = { lat, lon, t: agora };
    try {
      const f = C.fahrenheit ? '&temperature_unit=fahrenheit' : '';
      const [w, a] = await Promise.all([
        fetch(`https://api.open-meteo.com/v1/forecast?latitude=${lat.toFixed(3)}&longitude=${lon.toFixed(3)}&current=temperature_2m,weather_code,is_day${f}`).then((r) => r.json()),
        fetch(`https://air-quality-api.open-meteo.com/v1/air-quality?latitude=${lat.toFixed(3)}&longitude=${lon.toFixed(3)}&current=us_aqi`).then((r) => r.json()).catch(() => null),
      ]);
      const c = w && w.current; if (!c) return;
      const aqi = a && a.current && a.current.us_aqi;
      tempo.innerHTML = `<div class="w-t">${icone(c.weather_code, c.is_day)}${Math.round(c.temperature_2m)}°</div>` +
        (aqi != null ? `<div class="w-aqi">${esc(T('IQA', 'AQI'))} ${Math.round(aqi)} <i style="background:${corAqi(aqi)}"></i></div>` : '');
      tempo.classList.add('w-aberto');
    } catch (e) {}
  };

  // ------------------------------------------------------------------ o que o app chama
  window.wacos = {
    lateral: () => lateral(),
    focoBusca() { lateral(true); const i = busca && busca.querySelector('input'); if (i) { i.focus(); i.select(); } },
    buscar,
    async tipo(i) {
      const c = q('.mw-map-type-control');
      let ins = document.querySelectorAll('.mw-map-type-button input');
      if (!ins.length && c) { c.click(); await espera(80); ins = document.querySelectorAll('.mw-map-type-button input'); }
      if (ins[i]) ins[i].click();
      await espera(60);
      if (c && q('.map-type-popover.mw-shown')) c.click();
    },
  };

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', montar); else montar();
  setInterval(vigiar, 500);
  setInterval(desenharSugestoes, 150);
})();
