//! comum\jogos.h: quem é jogo (launcher, anti-cheat, motor) e quem é Chromium/Electron. Na dúvida, é jogo.
#![allow(dead_code)]

use std::path::Path;

fn existe(f: &str) -> bool {
    Path::new(f).exists()
}
/// launchers, anti-cheat, overlays de jogo e jogos conhecidos (nome do .exe, minúsculo)
pub fn exe_proibido(exe: &str) -> bool {
    const L: &[&str] = &[
        "steam.exe", "steamwebhelper.exe", "steamservice.exe", "gameoverlayui.exe", "gameoverlayui64.exe", "battle.net.exe", "agent.exe", "blizzard error.exe", "eadesktop.exe", "eabackgroundservice.exe", "ealauncher.exe",
        "origin.exe", "originwebhelperservice.exe", "epicgameslauncher.exe", "epicwebhelper.exe", "epiconlineservices.exe", "riotclientservices.exe", "riotclientux.exe", "riotclientuxrender.exe", "riot client.exe",
        "leagueclient.exe", "leagueclientux.exe", "leagueclientuxrender.exe", "league of legends.exe", "valorant.exe", "valorant-win64-shipping.exe", "vgc.exe", "vgtray.exe", "faceit.exe", "faceitclient.exe",
        "faceitservice.exe", "esportal.exe", "gamersclub.exe", "gcclient.exe", "easyanticheat.exe", "easyanticheat_eos.exe", "easyanticheat_setup.exe", "beservice.exe", "beservice_x64.exe", "belauncher.exe",
        "xigncode.exe", "nprotect.exe", "gameguard.exe", "ucldr_battlegrounds_gl.exe", "tslgame.exe", "ubisoftconnect.exe", "upc.exe", "uplaywebcore.exe", "galaxyclient.exe", "gogclient.exe", "xboxpcapp.exe",
        "gamebar.exe", "gamebarftserver.exe", "xboxappservices.exe", "robloxplayerbeta.exe", "robloxplayerlauncher.exe", "robloxstudiobeta.exe", "minecraftlauncher.exe", "minecraft.windows.exe", "javaw.exe",
        "rockstarlauncher.exe", "launcher.exe", "socialclubhelper.exe", "playgtav.exe", "gta5.exe", "overwolf.exe", "overwolfbrowser.exe", "medal.exe", "hoyoplay.exe", "launcherhoyoplay.exe", "genshinimpact.exe",
        "yuanshen.exe", "starrail.exe", "zenlesszonezero.exe", "wargaminggamecenter.exe", "wgc.exe", "amazongames.exe", "amazon games ui.exe", "itch.exe", "playnite.desktopapp.exe", "playnite.fullscreenapp.exe",
        "bsglauncher.exe", "escapefromtarkov.exe", "fortniteclient-win64-shipping.exe", "fortnitelauncher.exe", "cs2.exe", "csgo.exe", "dota2.exe", "r5apex.exe", "r5apex_dx12.exe", "overwatch.exe", "rainbowsix.exe",
        "rainbowsix_be.exe", "cod.exe", "modernwarfare.exe", "blackops6.exe", "destiny2.exe", "rustclient.exe", "pubg.exe", "eldenring.exe", "start_protected_game.exe", "osu!.exe", "lutris.exe",
    ];
    L.contains(&exe)
}
/// pastas de jogos (caminho completo em minúsculas)
pub fn caminho_de_jogo(c: &str) -> bool {
    const P: &[&str] = &[
        "\\steamapps\\", "\\steam\\", "\\riot games\\", "\\epic games\\", "\\ea games\\", "\\ea app\\", "\\electronic arts\\", "\\origin games\\", "\\battle.net\\", "\\blizzard", "\\ubisoft", "\\gog galaxy\\",
        "\\gog games\\", "\\xboxgames\\", "\\rockstar games\\", "\\easyanticheat", "\\battleye", "\\games\\", "\\jogos\\", "\\hoyoplay\\", "\\mihoyo\\", "\\genshin impact", "\\wargaming", "\\amazon games\\",
        "\\itch\\apps\\", "\\riot vanguard\\", "\\faceit", "\\battlestate games\\", "\\call of duty\\", "\\overwatch\\", "\\roblox\\", "\\.minecraft\\", "\\minecraft", "\\microsoft.gaming",
        "\\windowsapps\\microsoft.xbox", "\\playnite\\", "\\heroic\\",
    ];
    P.iter().any(|p| c.contains(p))
}
/// Apps que usam a faixa do título para abas e comandos do documento.
pub fn barra_de_documentos(exe: &str) -> bool {
    matches!(exe, "wps.exe" | "et.exe" | "wpp.exe" | "wpspdf.exe" | "tencentdocs.exe")
}
/// motores de jogo (classe da janela principal)
/// janelas com a barra desenhada pelo próprio app que não são Chromium e recebem os botões do Mac experimentais
/// (barra_mac_propria): WinUI 3 (WhatsApp, Fotos, Paint),
/// Word, Excel, PowerPoint e Firefox/Zen com as abas na barra. O Outlook clássico fica fora (#322)
pub fn classe_barra_propria(cls: &str) -> bool {
    // sem o ApplicationFrameWindow (UWP, 07/12/2026): os botões do Windows do quadro ficam por cima da faixa
    // sem o Windows Terminal (CASCADIA_HOSTING_WINDOW_CLASS, 07/12/2026, o usuário preferiu): fica com a barra e os botões
    // do Windows; as abas na barra brigavam com os semáforos e a ilha XAML não aceita cliques repassados
    // sem o Bloco de Notas novo (Notepad, 15/12/2026, Zeus Live no Discord, reproduzido pela equipe): as abas na barra
    // brigavam com os semáforos do mesmo jeito e nenhum botão respondia (nem fechar, nem nova aba); o Bloco de Notas
    // clássico tem barra do Windows de verdade e continua no caminho normal pelo WS_CAPTION
    matches!(cls, "WinUIDesktopWin32WindowClass" | "OpusApp" | "XLMAIN" | "PPTFrameClass" | "MozillaWindowClass")
}
/// Discord novo em Rust ("Phoenix"): a janela é do GPUI (a classe do editor Zed), com a mesma barra do Discord antigo
/// (setas à esquerda, botões do Windows à direita). Só o Discord: os outros apps do GPUI não foram conferidos
pub const CLASSE_GPUI: &str = "Zed::Window";
pub fn discord_phoenix(cls: &str, exe: &str) -> bool {
    cls == CLASSE_GPUI && exe.eq_ignore_ascii_case("discord.exe")
}
/// Word, Excel e PowerPoint: o Office desenha botões próprios na barra de título (o Salvar do Word na Barra de
/// Acesso Rápido). O Outlook clássico fica fora (#322), como em classe_barra_propria
pub fn classe_office(cls: &str) -> bool {
    matches!(cls, "OpusApp" | "XLMAIN" | "PPTFrameClass")
}
pub fn classe_de_jogo(cls: &str) -> bool {
    const C: &[&str] = &["UnrealWindow", "UnityWndClass", "SDL_app", "GLFW30", "Valve001", "CryENGINE", "RiotWindowClass", "LWJGL", "SFML_Window", "OgreD3D11Wnd", "TankWindowClass", "Godot_Engine", "GodotWindow", "raylib", "GameMaker", "YYGameMakerYY", "OsuWindow", "Respawn001", "Tarkov"];
    C.contains(&cls)
}
fn marcas_de_jogo(pasta: &str) -> bool {
    const F: &[&str] = &[
        "UnityPlayer.dll", "GameAssembly.dll", "steam_api64.dll", "steam_api.dll", "steamclient64.dll", "EOSSDK-Win64-Shipping.dll", "EOSSDK-Win32-Shipping.dll", "galaxy64.dll", "Galaxy.dll", "BEClient_x64.dll",
        "BEClient.dll", "EasyAntiCheat", "BattlEye", "EasyAntiCheat_EOS_Setup.exe", "start_protected_game.exe", "discord_game_sdk.dll", "bink2w64.dll", "PhysX3_x64.dll", "PhysX_64.dll", "fmodstudio.dll", "fmod.dll",
        "amd_ags_x64.dll", "nvngx_dlss.dll", "sl.interposer.dll", "xess.dll", "libxess.dll",
        "SDL2.dll", "SDL3.dll", // jogos, portes e emuladores feitos com o SDL (issue #378)
    ];
    F.iter().any(|f| existe(&format!("{pasta}\\{f}")))
}
fn anti_cheat_ao_lado(pasta: &str) -> bool {
    ["BEClient_x64.dll", "BEClient.dll", "EasyAntiCheat", "BattlEye", "EasyAntiCheat_EOS_Setup.exe", "start_protected_game.exe"].iter().any(|f| existe(&format!("{pasta}\\{f}")))
}
/// a pasta do .exe, cortada no texto original: a posição achada no texto em minúsculas não vale nele (o to_lowercase
/// muda o tamanho em bytes: "İ" vira "i̇", um byte a mais), e um caminho com "İ" (uma pasta de usuário "İsmail") cortava no
/// lugar errado ou derrubava o Shell no meio de um caractere
fn pasta_de(orig: &str) -> &str {
    orig.rfind('\\').map(|i| &orig[..i]).unwrap_or("")
}
/// o OBS Studio tem cara de jogo mas não é (com anti-cheat ao lado continua fora)
pub fn programa_nao_jogo(orig: &str) -> bool {
    let c = orig.to_lowercase();
    let Some(barra) = c.rfind('\\') else { return false };
    let exe = &c[barra + 1..];
    let obs = matches!(exe, "obs64.exe" | "obs32.exe" | "obs.exe") && (c.contains("\\bin\\64bit\\") || c.contains("\\bin\\32bit\\")) && existe(&format!("{}\\obs.dll", pasta_de(orig)));
    obs && !anti_cheat_ao_lado(pasta_de(orig))
}
/// o .exe é de jogo / launcher / anti-cheat? (caminho completo; não abre o processo)
pub fn programa_de_jogo(orig: &str) -> bool {
    // a resposta de cada programa fica guardada: as marcas ao lado do .exe são procuradas no disco uma vez só
    // (antes, cada tela cheia repetia dezenas de consultas e a interface chegou a travar por quase 7 s)
    static VISTOS: std::sync::Mutex<Option<std::collections::HashMap<String, bool>>> = std::sync::Mutex::new(None);
    if let Some(r) = VISTOS.lock().ok().and_then(|m| m.as_ref().and_then(|m| m.get(orig).copied())) {
        return r;
    }
    let r = programa_de_jogo_disco(orig);
    if let Ok(mut m) = VISTOS.lock() {
        let m = m.get_or_insert_with(Default::default);
        if m.len() > 512 {
            m.clear();
        }
        m.insert(orig.to_string(), r);
    }
    r
}
fn programa_de_jogo_disco(orig: &str) -> bool {
    if programa_nao_jogo(orig) {
        return false;
    }
    let c = orig.to_lowercase();
    let Some(barra) = c.rfind('\\') else { return false };
    let exe = &c[barra + 1..];
    if exe_proibido(exe) || caminho_de_jogo(&c) {
        return true;
    }
    if c.contains("\\binaries\\win64\\") || c.contains("\\binaries\\win32\\") || c.contains("-shipping.exe") || c.contains("_be.exe") || c.contains("_eac.exe") {
        return true;
    }
    marcas_de_jogo(pasta_de(orig))
}
/// app Chromium/Electron: navegadores conhecidos pelo nome; Electron/CEF pelos pacotes ao lado do .exe
pub fn programa_chromium(orig: &str) -> bool {
    let c = orig.to_lowercase();
    let Some(barra) = c.rfind('\\') else { return false };
    let exe = &c[barra + 1..];
    if ["chrome.exe", "msedge.exe", "brave.exe", "vivaldi.exe", "opera.exe", "opera_gx.exe", "chromium.exe", "thorium.exe", "arc.exe", "aside.exe", "zephium.exe", "yandex.exe", "browser.exe", "code.exe", "code - insiders.exe"].contains(&exe) {
        return true;
    }
    let pasta = pasta_de(orig);
    if pacotes_chromium(pasta) {
        return true;
    }
    // o VS Code novo guarda os pacotes numa subpasta com o começo do commit no nome (fd90a6deb0\), e ao lado do .exe não
    // sobra nenhum. As pastas do Windows ficam fora: não têm Electron e listar o System32 custa caro (PR #20)
    !c.contains("\\windows\\")
        && std::fs::read_dir(pasta).is_ok_and(|d| {
            d.flatten().any(|e| {
                let nome = e.file_name();
                let nome = nome.to_string_lossy();
                nome.len() >= 8 && nome.bytes().all(|b| b.is_ascii_hexdigit()) && pacotes_chromium(&format!("{pasta}\\{nome}"))
            })
        })
}
fn pacotes_chromium(pasta: &str) -> bool {
    ["resources.pak", "chrome_100_percent.pak", "icudtl.dat", "v8_context_snapshot.bin", "snapshot_blob.bin"].iter().filter(|f| existe(&format!("{pasta}\\{f}"))).count() >= 2
}

#[test]
fn document_title_bars_match_only_the_intended_executables() {
    for exe in ["wps.exe", "et.exe", "wpp.exe", "wpspdf.exe", "tencentdocs.exe"] {
        assert!(barra_de_documentos(exe), "{exe}");
    }
    for exe in ["notepad.exe", "chrome.exe", "mywps.exe", "wpshelper.exe", "tencentdocs-helper.exe"] {
        assert!(!barra_de_documentos(exe), "{exe}");
    }
}

#[test]
fn electron_ao_lado_ou_na_subpasta_do_commit() {
    let raiz = std::env::temp_dir().join(format!("wacos-jogos-{}", std::process::id()));
    // (programa, pasta dos pacotes, quantos pacotes, é Chromium?)
    let casos = [("lado", "", 2, true), ("commit", "fd90a6deb0", 2, true), ("um_so", "fd90a6deb0", 1, false), ("outra", "resources", 2, false), ("curta", "fd90", 2, false)];
    let achados: Vec<bool> = casos
        .iter()
        .map(|(app, sub, n, _)| {
            let pasta = raiz.join(app).join(sub);
            std::fs::create_dir_all(&pasta).unwrap();
            for f in ["resources.pak", "icudtl.dat"].iter().take(*n) {
                std::fs::write(pasta.join(f), "").unwrap();
            }
            programa_chromium(&raiz.join(app).join("App.exe").to_string_lossy())
        })
        .collect();
    let _ = std::fs::remove_dir_all(&raiz);
    assert_eq!(achados, casos.map(|c| c.3));
}

#[test]
fn aside_e_reconhecido_como_chromium() {
    assert!(programa_chromium(r"C:\Users\u\AppData\Local\Programs\Aside\aside.exe"));
}

#[test]
fn zephium_eh_reconhecido_como_chromium() {
    assert!(programa_chromium(r"C:\Program Files\Zephium\zephium.exe"));
    assert!(programa_chromium(r"C:\Program Files\Zephium\Zephium.EXE"));
}
