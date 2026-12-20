// Recursos de cada programa (o tools\recursos.ps1 + rc + /MANIFEST:EMBED, como fazia o build.cmd do C++): ícone e VERSIONINFO
// vêm de %WACOS_RES%\<nome>.res, que o build-rust.ps1 gera antes do cargo (sem a variável: sem ícone, como o C++
// sem o pacote de ícones); o manifesto (recursos\*.manifest) entra em todo .exe. Usado como build script por todas
// as crates que geram programa ou DLL (build = "../recursos/build.rs"), e incluído no build.rs do Relógio.
fn recursos() {
    use std::path::PathBuf;
    let dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let raiz = dir.ancestors().find(|d| d.join("recursos").join("app.manifest").exists()).map(|d| d.join("recursos")).expect("pasta recursos");
    println!("cargo:rerun-if-env-changed=WACOS_RES");
    println!("cargo:rerun-if-changed={}", raiz.join("app.manifest").display());
    println!("cargo:rerun-if-changed={}", raiz.join("comctl6.manifest").display());
    let toml = std::fs::read_to_string(dir.join("Cargo.toml")).unwrap_or_default();
    // [[bin]] e [lib] com o nome do arquivo que sai
    let mut alvos: Vec<(String, bool)> = Vec::new();
    let mut secao = String::new();
    for l in toml.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            secao = t.to_string();
        } else if let Some(v) = t.strip_prefix("name").map(|r| r.trim_start()).and_then(|r| r.strip_prefix('=')) {
            let v = v.trim().trim_matches('"').to_string();
            if secao == "[[bin]]" {
                alvos.push((v, false));
            } else if secao == "[lib]" {
                alvos.push((v, true));
            }
        }
    }
    let x86 = std::env::var("CARGO_CFG_TARGET_ARCH").map(|a| a == "x86").unwrap_or(false);
    let res = std::env::var("WACOS_RES").ok().map(PathBuf::from);
    for (nome, dll) in &alvos {
        // a DLL das janelas de 32 bits tem os recursos dela (WacOSWindow32)
        let nome_res = if *dll && x86 { format!("{nome}32") } else { nome.clone() };
        if !*dll {
            let mut m = vec![raiz.join("app.manifest")];
            if nome == "WacOSFinder" || nome == "MenuTeste" || nome == "WacOSControlesTeste" {
                m.push(raiz.join("comctl6.manifest"));
            }
            println!("cargo:rustc-link-arg-bin={nome}=/MANIFEST:EMBED");
            for f in m {
                println!("cargo:rustc-link-arg-bin={nome}=/MANIFESTINPUT:{}", f.display());
            }
        }
        if let Some(r) = res.as_ref().map(|d| d.join(format!("{nome_res}.res"))).filter(|p| p.exists()) {
            println!("cargo:rerun-if-changed={}", r.display());
            if *dll {
                println!("cargo:rustc-link-arg-cdylib={}", r.display());
            } else {
                println!("cargo:rustc-link-arg-bin={nome}={}", r.display());
            }
        }
    }
}
