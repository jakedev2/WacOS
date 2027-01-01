# Build do WacOS (a única edição: o C++ saiu do repositório, a história dele fica na tag cpp-final; não usa o
# tools\publicar.ps1 nem bin\). Saída: rust-teste\dist\WacOS-Rust\bin com os mesmos nomes de arquivo do C++, pronta para o instalar-rust.ps1.
#   powershell -File rust-teste\build-rust.ps1 [-SemRecursos] [-Debug]
# Passos: 1) ícones e VERSIONINFO pelo tools\recursos.ps1, numa pasta própria (target\res), e o rc do Windows SDK;
# 2) cargo build --release (64 bits) com WACOS_RES apontando para lá; 3) a WacOSWindow32.dll, a DialogoMac32.dll e a
# WacOSGancho32.dll (alvo i686); 4) copia para dist.
# -Unica (01/12/2026, o usuário decidiu publicar só o Rust): compila como a edição única (comum::edicao::UNICA:
# Programs\WacOS, tarefa "WacOS", atualiza pelo GitHub), numa pasta de compilação à parte (target-unica, para não
# misturar com o beta), saída em dist\WacOS-Unica\bin, sem o WacOSTroca. Com -Zip sai o pacote da release.
param([switch]$SemRecursos, [switch]$Debug, [switch]$Zip, [string]$Versao, [switch]$Unica, [switch]$Arm64, [switch]$SemSafari)
$ErrorActionPreference = 'Stop'
$aqui = $PSScriptRoot
$repo = Split-Path $aqui -Parent
$res = Join-Path $aqui 'target\res'
$dist = Join-Path $aqui $(if ($Arm64) { 'dist\WacOS-Unica-arm64' } elseif ($Unica) { 'dist\WacOS-Unica' } else { 'dist\WacOS-Rust' })
# -Arm64: pacote nativo ARM64 (Windows on Arm): alvo aarch64, rc do SDK arm64; as DLLs de gancho são ARM64,
# então apps x64 emulados e de 32 bits ficam sem o gancho de janela (a tabela de assinaturas do Chromium é x86_64)
$alvo = if ($Arm64) { 'aarch64-pc-windows-msvc' } else { $null }
$tgt = Join-Path $aqui $(if ($Unica) { 'target-unica' } else { 'target' })
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
# os caminhos do código (C:\Users\<conta>\...) ficam dentro dos .exe nas mensagens de pânico: trocados por um
# genérico, o nome da conta do Windows não vai no pacote (o tools\empacotar.ps1 recusa o pacote se achar)
# +crt-static: o runtime do Visual C++ (VCRUNTIME140.dll) vai dentro de cada .exe/.dll; num Windows recém-formatado,
# sem o Visual C++ Redistributable, nem o instalador abria. (O UCRT, api-ms-win-crt-*, já vem no Windows 10/11.)
# CARGO_ENCODED_RUSTFLAGS (separados por 0x1F): no RUSTFLAGS o cargo separa por espaço, e uma conta com espaço no nome
# (C:\Users\Nome Sobrenome) partia o --remap-path-prefix ao meio e o build nem começava
Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
$env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$($env:USERPROFILE)=C:\Users\user", '-C', 'target-feature=+crt-static') -join [char]0x1F
if ($Unica) { $env:WACOS_EDICAO_UNICA = '1'; $env:CARGO_TARGET_DIR = $tgt }
else { Remove-Item Env:WACOS_EDICAO_UNICA -ErrorAction SilentlyContinue; Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue }

if (-not $SemRecursos) {
    & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $repo 'tools\recursos.ps1') -Out $res | Out-Null
    # o rc.exe mais novo do Windows SDK
    $rc = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\$(if ($Arm64) { 'arm64' } else { 'x64' })\rc.exe" -ErrorAction SilentlyContinue |
        Sort-Object { [version]($_.Directory.Parent.Name) } -ErrorAction SilentlyContinue | Select-Object -Last 1
    if (-not $rc) { throw 'rc.exe do Windows SDK não encontrado (instale o Windows 10/11 SDK)' }
    $inc = Join-Path (Split-Path (Split-Path (Split-Path $rc.FullName))) '..\Include'
    $ver = $rc.Directory.Parent.Name
    $incs = @("$inc\$ver\um", "$inc\$ver\shared") | Where-Object { Test-Path $_ }
    Push-Location $res
    try {
        foreach ($f in Get-ChildItem *.rc) {
            $rcArgs = @('/nologo') + ($incs | ForEach-Object { "/i`"$_`"" }) + @("/fo$($f.BaseName).res", $f.Name)
            & $rc.FullName @rcArgs | Out-Null
            if ($LASTEXITCODE) { throw "rc falhou em $($f.Name)" }
        }
    } finally { Pop-Location }
    $env:WACOS_RES = $res
    Write-Host "recursos: $((Get-ChildItem $res -Filter *.res).Count) .res em $res"
} else { Remove-Item Env:WACOS_RES -ErrorAction SilentlyContinue }

Push-Location $aqui
try {
    $perfil = @()
    if (-not $Debug) { $perfil += '--release' }
    if ($alvo) { $perfil += @('--target', $alvo) }
    # ARM64: a carregadora do gancho não entra no pacote (ver abaixo), então nem é compilada
    $fora = @(if ($Arm64) { '--exclude'; 'wacos-gancho' })
    & cargo build @perfil --workspace @fora
    if ($LASTEXITCODE) { throw 'cargo build (64 bits) falhou' }
    # as DLLs que entram nos programas dos outros: perfil dll (panic = "unwind", o pânico não derruba o programa)
    $pdll = if ($Debug) { @() } else { @('--profile', 'dll') }
    if ($alvo) { $pdll += @('--target', $alvo) }
    & cargo build @pdll -p wacos-janelas -p wacos-dialogo
    if ($LASTEXITCODE) { throw 'cargo build das DLLs (64 bits) falhou' }
    if (-not $Arm64) {
        & cargo build @pdll --target i686-pc-windows-msvc -p wacos-janelas -p wacos-dialogo
        if ($LASTEXITCODE) { throw 'cargo build da WacOSWindow32.dll falhou' }
        # a carregadora do gancho de 32 bits (a de 64 sai no build do workspace): perfil release, panic = "abort" (no_std)
        $prel = @(if (-not $Debug) { '--release' })  # @(...): um item só não vira string (o splat passaria letra por letra)
        & cargo build @prel --target i686-pc-windows-msvc -p wacos-gancho
        if ($LASTEXITCODE) { throw 'cargo build da WacOSGancho32.dll falhou' }
    }
} finally { Pop-Location }

$sai = if ($Debug) { 'debug' } else { 'release' }
$sdll = if ($Debug) { 'debug' } else { 'dll' }
$t64 = if ($alvo) { Join-Path $tgt "$alvo\$sai" } else { Join-Path $tgt $sai }
$d64 = if ($alvo) { Join-Path $tgt "$alvo\$sdll" } else { Join-Path $tgt $sdll }
$t32 = Join-Path $tgt "i686-pc-windows-msvc\$sdll"
$bin = Join-Path $dist 'bin'
New-Item -ItemType Directory -Force $bin | Out-Null
# fora da release (-Unica): o WacOSTroca (não há outra edição para trocar) e os apps que ainda não estão prontos.
# O Safari voltou ao pacote em 18/12/2026 (pronto para a build 72, pedido do usuário); a janela de teste dos controles fica fora.
$foraDaRelease = @('WacOSTroca.exe', 'WacOSKitGallery.exe', 'WacOSControlesTeste.exe', 'WacOSLiquidoTeste.exe', 'WacOSVidroApple.exe')
# -SemSafari (19/12/2026): a build 72 sai sem o Safari (o usuário ainda não liberou); a instalação do PC continua com ele.
if ($SemSafari) { $foraDaRelease += 'WacOSSafari.exe' }
Get-ChildItem $t64 -Filter 'WacOS*.exe' | Where-Object { -not ($Unica -and $foraDaRelease -contains $_.Name) } | Copy-Item -Destination $bin -Force
# os PDBs dos .exe e das DLLs guardados FORA do pacote (nem no zip da release nem na instalação), um por commit: com eles
# as pilhas dos travou-*.dmp e do 'sentinela:' do shell.log viram nomes de função. Fica com os 6 mais recentes
$pdbRaiz = Join-Path (Split-Path $dist -Parent) ('pdb-' + (Split-Path $dist -Leaf))
$pdbCommit = (& git -C $aqui rev-parse --short=8 HEAD 2>$null)
if (-not $pdbCommit) { $pdbCommit = Get-Date -Format 'yyyyMMdd-HHmmss' }
$pdbDir = Join-Path $pdbRaiz $pdbCommit
New-Item -ItemType Directory -Force $pdbDir | Out-Null
Get-ChildItem $t64 -Filter '*.pdb' | Where-Object { $_.BaseName -like 'WacOS*' -or $_.BaseName -eq 'DialogoMac' } | Copy-Item -Destination $pdbDir -Force
Get-ChildItem $t64 -Filter 'WacOS*.exe' | Copy-Item -Destination $pdbDir -Force # o .exe junto: o depurador confere o PDB por ele
Get-ChildItem $pdbRaiz -Directory | Sort-Object LastWriteTime -Descending | Select-Object -Skip 6 | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "pdb: $pdbDir"
if ($Unica) { foreach ($n in $foraDaRelease) { Remove-Item (Join-Path $bin $n) -Force -ErrorAction SilentlyContinue } }
Copy-Item (Join-Path $d64 'WacOSWindow.dll') $bin -Force
Copy-Item (Join-Path $d64 'DialogoMac.dll') $bin -Force
if (-not $Arm64) {
    Copy-Item (Join-Path $t32 'WacOSWindow.dll') (Join-Path $bin 'WacOSWindow32.dll') -Force
    # o Abrir/Salvar do Mac nos programas de 32 bits (WOW6432Node), como a DialogoMac32.dll do C++
    Copy-Item (Join-Path $t32 'DialogoMac.dll') (Join-Path $bin 'DialogoMac32.dll') -Force
}
# ferramentas de teste à parte (não vão para a instalação)
$ferr = Join-Path $dist 'ferramentas'
New-Item -ItemType Directory -Force $ferr | Out-Null
foreach ($n in 'DialogoTeste', 'BandejaTeste', 'MenuTeste', 'perfil', 'svg2png') { Copy-Item (Join-Path $t64 "$n.exe") $ferr -Force }
# a carregadora do gancho (rust-teste\gancho, no_std e sem CRT, determinística): WacOSGancho.dll (64 bits) e
# WacOSGancho32.dll (o mesmo código no alvo i686). No ARM64 o pacote segue sem ela, como antes (o Shell cai no gancho
# direto pela WacOSWindow.dll quando não acha a carregadora)
if (-not $Arm64) {
    Copy-Item (Join-Path $t64 'WacOSGancho.dll') $bin -Force
    Copy-Item (Join-Path $tgt "i686-pc-windows-msvc\$sai\WacOSGancho.dll") (Join-Path $bin 'WacOSGancho32.dll') -Force
}
# num worktree o icones\ completo pode estar só no checkout principal: procura nele também (abaixo)
$principal = Split-Path (git -C $repo rev-parse --path-format=absolute --git-common-dir) -Parent
# os papéis de parede interativos do WacOS (Ajustes > Papel de Parede > Interativos do WacOS), dentro de bin\ para o
# instalador e a atualização levarem junto
robocopy (Join-Path $aqui 'recursos\papeis') (Join-Path $bin 'papeis') /E /R:1 /W:1 /NFL /NDL /NJH /NJS /NP | Out-Null
# o pacote como o do C++ (o WacOSSetup ao lado de bin\ instala daqui para %LOCALAPPDATA%\Programs\WacOS-Rust):
# icones\: o repositório não tem tudo (leopard\ e goldengate\ saem do pacote montado no PC), então a base é o
# icones\ da instalação do C++, e o do repositório por cima; sons\ e o cursor também vêm da instalação do C++
# (como no tools\empacotar.ps1). Tudo só lido.
Copy-Item (Join-Path $bin 'WacOSSetup.exe') $dist -Force
$cpp = Join-Path $env:LOCALAPPDATA 'Programs\WacOS'
foreach ($d in @(@("$cpp\icones", 'icones'), @("$repo\icones", 'icones'), @("$principal\icones", 'icones'), @("$cpp\sons", 'sons'), @("$cpp\cursor\Leopard", 'cursor-leopard\Leopard'))) {
    $alvo = Join-Path $dist $d[1]
    if (Test-Path $d[0]) {
        New-Item -ItemType Directory -Force $alvo | Out-Null
        # icones\simbolos (os .svg dos SF Symbols da Apple) não vai mais no pacote: os símbolos vêm da SF Pro do
        # usuário ou dos desenhos próprios (comum::simbolo_vetor), mesmo que a instalação antiga ainda tenha a pasta
        robocopy $d[0] $alvo /E /XO /XD simbolos /R:1 /W:1 /NFL /NDL /NJH /NJS /NP | Out-Null
    }
}
# Limpeza: cada mudança de feature do crate windows gera uma cópia nova (~600 MB) em <perfil>\build\windows\<hash>
# e o cargo nunca apaga as velhas (35 cópias = 16 GB em 09/12). Fica só com as 2 mais recentes de cada perfil.
foreach ($w in @(Get-ChildItem $tgt -Directory -ErrorAction SilentlyContinue | ForEach-Object { Join-Path $_.FullName 'build\windows' } | Where-Object { Test-Path $_ })) {
    Get-ChildItem $w -Directory | Sort-Object LastWriteTime -Descending | Select-Object -Skip 2 | ForEach-Object {
        Remove-Item -Recurse -Force $_.FullName -ErrorAction SilentlyContinue
    }
}
$sha = (git -C $repo rev-parse --short HEAD).Trim()
# bin\versao.txt como o do publicar.ps1 (versão, commit, data); a versão diz que é a edição em Rust
# -Versao build-N (a release em que o zip vai): o Ajustes da edição em Rust compara com a mais nova do GitHub (issue #326)
$ver = if ($Versao) { $Versao } else { "rust-$sha" }
Set-Content -Encoding utf8 (Join-Path $bin 'versao.txt') @($ver, $sha, (Get-Date -Format 'yyyy-MM-dd HH:mm'))
# -Zip: o pacote como asset da release (WacOS-Rust.zip, o que o WacOSTroca --instalar baixa); as ferramentas de teste ficam de fora
if ($Zip) {
    $z = Join-Path (Split-Path $dist -Parent) 'WacOS-Rust.zip'
    Remove-Item $z -ErrorAction SilentlyContinue
    & tar.exe -a -c -f $z --exclude ferramentas -C $dist .
    Write-Host "zip: $z ($([math]::Round((Get-Item $z).Length / 1MB)) MB)"
}
Write-Host "pronto: $dist"
