# Gera os recursos de cada programa: ícone (.ico feito do PNG do pacote em icones\sequoia) e VERSIONINFO
# com o nome localizado que os docks de terceiros e o Gerenciador de Tarefas mostram.
# Sem o pacote de ícones (pasta icones\sequoia), gera só a versão (o .exe fica com o ícone padrão).
param([string]$Out = (Join-Path $PSScriptRoot '..\rust-teste\target\res'))
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$pack = Join-Path $PSScriptRoot '..\icones\sequoia'
New-Item -ItemType Directory -Force $Out | Out-Null

# nome do arquivo | descrição (Gerenciador de Tarefas) | PNG do pacote
$itens = @(
    'WacOSShell|WacOS (Menu Bar, Dock and Spotlight)|Launchpad.png',
    'WacOSFinder|Finder|Finder.png',
    'WacOSSettings|System Settings|Settings.png',
    'WacOSActivityMonitor|Activity Monitor|Activity Monitor.png',
    'WacOSTerminal|Terminal|Terminal.png',
    'WacOSCalculator|Calculator|Calculator.png',
    'WacOSNotes|Notes|Notes.png',
    'WacOSScreenshot|Screenshot|Screenshot.png',
    'WacOSPreview|Preview|Preview.png',
    'WacOSArchiveUtility|Archive Utility|zip.png',
    'WacOSReminders|Reminders|Reminders.png',
    'WacOSCalendar|Calendar|Calendar.png',
    'WacOSTextEdit|TextEdit|Textedit.png',
    'WacOSClock|Clock|Clock.png',
    'WacOSWeather|Weather|Weather.png',
    'WacOSMaps|Maps|Maps.png',
    'WacOSAppStore|App Store|App Store.png',
    'WacOSSafari|Safari|Safari.png',
    'WacOSMusic|Music|Music.png',
    'WacOSQuickTime|QuickTime Player|QuickTime Player.png',
    'WacOSForceQuit|Force Quit Applications|Activity Monitor.png',
    'WacOSContacts|Contacts|Contacts.png',
    'WacOSPhotos|Photos|Photos.png',
    'WacOSPhotoBooth|Photo Booth|Photo Booth.png',
    'WacOSTimeMachine|Time Machine|Time Machine.png',
    'WacOSStickies|Stickies|stickynotes.png',
    'WacOSFontBook|Font Book|font book.png',
    'WacOSDictionary|Dictionary|Dictionary.png',
    'WacOSVoiceMemos|Voice Memos|Voice Memos.png',
    'WacOSPasswords|Passwords|keys.png',
    'WacOSDigitalColorMeter|Digital Color Meter|color sync.png',
    'WacOSTitleBars|WacOS Title Bars|',
    'WacOSSetup|WacOS Setup|repo:docs\logo-256.png',
    'WacOSWindow|WacOS Window Frames|',
    'WacOSWindow32|WacOS Window Frames (32-bit)|',
    'WacOSGancho|WacOS Window Frames Loader|',
    'WacOSGancho32|WacOS Window Frames Loader (32-bit)|',
    # a DLL do Abrir/Salvar do Mac (edição em Rust) também entra nos programas dos outros: com a versão, como as outras
    'DialogoMac|WacOS Open and Save Dialogs|',
    'DialogoMac32|WacOS Open and Save Dialogs (32-bit)|'
)

# Usa os mesmos nomes e traduções do Shell. Cada idioma tem seu próprio VERSIONINFO:
# leitores que consultam só a primeira Translation (MyDockFinder) recebem o idioma escolhido pelo Windows.
$repo = Split-Path $PSScriptRoot -Parent
$nomes = @{}
$apps = [IO.File]::ReadAllText((Join-Path $repo 'rust-teste\shell\src\apps.rs'))
foreach ($m in [regex]::Matches($apps, '\("(wacos[^"\r\n]+\.exe)", "([^"\r\n]+)", "([^"\r\n]+)"\)')) {
    $nomes[$m.Groups[1].Value] = @($m.Groups[2].Value, $m.Groups[3].Value)
}
$idiomas = @(
    @('en', 0x0409), @('pt', 0x0416), @('es', 0x0c0a), @('fr', 0x040c), @('de', 0x0407),
    @('it', 0x0410), @('ja', 0x0411), @('zh', 0x0804), @('ko', 0x0412), @('ru', 0x0419),
    @('pl', 0x0415), @('tr', 0x041f), @('vi', 0x042a), @('ar', 0x0c01), @('zh_tw', 0x0404)
)
$traducoes = @{}
foreach ($idioma in $idiomas) {
    $codigo = $idioma[0]
    $d = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
    $arquivos = @("rust-teste\comum\idioma\base\idioma_$codigo.inc", "rust-teste\comum\idioma\idioma_$codigo.inc", "rust-teste\comum\idioma\instalador_$codigo.inc")
    foreach ($arquivo in $arquivos) {
        $path = Join-Path $repo $arquivo
        if (!(Test-Path $path)) { continue }
        foreach ($m in [regex]::Matches([IO.File]::ReadAllText($path), '\{\s*L"([^"\\]*)"\s*,\s*L"([^"\\]*)"\s*\}')) {
            $d[$m.Groups[1].Value] = $m.Groups[2].Value
        }
    }
    $traducoes[$codigo] = $d
}

# .ico com várias resoluções, cada uma guardada como PNG (aceito desde o Vista)
function Make-Ico([string]$png, [string]$ico) {
    $src = [Drawing.Image]::FromFile($png)
    $frames = @()
    try {
        foreach ($s in 16, 20, 24, 32, 40, 48, 64, 128, 256) {
            $bmp = New-Object Drawing.Bitmap $s, $s, ([Drawing.Imaging.PixelFormat]::Format32bppArgb)
            $g = [Drawing.Graphics]::FromImage($bmp)
            $g.InterpolationMode = 'HighQualityBicubic'; $g.SmoothingMode = 'HighQuality'; $g.PixelOffsetMode = 'HighQuality'; $g.CompositingQuality = 'HighQuality'
            if ($png -like '*logo*') { $g.InterpolationMode = 'NearestNeighbor'; $g.PixelOffsetMode = 'Half' }  # o logo é pixel art: sem borrar
            $g.DrawImage($src, 0, 0, $s, $s); $g.Dispose()
            $ms = New-Object IO.MemoryStream; $bmp.Save($ms, [Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
            $frames += , @($s, $ms.ToArray())
        }
    } finally { $src.Dispose() }
    $fs = [IO.File]::Create($ico); $w = New-Object IO.BinaryWriter $fs
    $w.Write([UInt16]0); $w.Write([UInt16]1); $w.Write([UInt16]$frames.Count)
    $off = 6 + 16 * $frames.Count
    foreach ($f in $frames) {
        $s = $f[0]; $d = $f[1]
        $w.Write([byte]($s % 256)); $w.Write([byte]($s % 256)); $w.Write([byte]0); $w.Write([byte]0)
        $w.Write([UInt16]1); $w.Write([UInt16]32); $w.Write([UInt32]$d.Length); $w.Write([UInt32]$off)
        $off += $d.Length
    }
    foreach ($f in $frames) { $w.Write([byte[]]$f[1]) }
    $w.Close()
}

foreach ($linha in $itens) {
    $nome, $desc, $png = $linha.Split('|')
    $ext = if ($nome -like 'WacOSWindow*' -or $nome -like 'WacOSGancho*' -or $nome -like 'DialogoMac*') { 'dll' } else { 'exe' }
    $iconLine = ''
    # "repo:<caminho>": um PNG do próprio repositório (o logo do WacOS, docs\logo-256.png) em vez do pacote de ícones
    $pngPath = if ($png -like 'repo:*') { Join-Path (Split-Path $PSScriptRoot -Parent) $png.Substring(5) } elseif ($png) { Join-Path $pack $png } else { '' }
    if ($pngPath -and (Test-Path $pngPath)) {
        $ico = Join-Path $Out "$nome.ico"
        if (!(Test-Path $ico) -or (Get-Item $ico).LastWriteTime -lt (Get-Item $pngPath).LastWriteTime) { Make-Ico $pngPath $ico }
        $iconLine = "1 ICON `"$nome.ico`""
        # o instalador desenha o logo na barra lateral: o PNG vai embutido (recurso 2, RCDATA)
        if ($nome -eq 'WacOSSetup') { $iconLine += "`r`n2 RCDATA `"" + ($pngPath -replace '\\', '\\') + "`"" }
    }
    $rc = @"
#include <winver.h>
#pragma code_page(65001)
$iconLine
"@
    $nomeLocalizado = $nomes["$nome.exe"]
    $variantes = $idiomas
    if (!$nomeLocalizado) { $variantes = ,$idiomas[0] }
    foreach ($idioma in $variantes) {
        $codigo, $lang = $idioma
        $descricao = $desc
        if ($nomeLocalizado) {
            $pt, $en = $nomeLocalizado
            $d = $traducoes[$codigo]
            $descricao = if ($codigo -eq 'pt') { $pt } elseif ($codigo -eq 'en') { $en } elseif ($d.ContainsKey("$pt|$en")) { $d["$pt|$en"] } elseif ($d.ContainsKey($pt)) { $d[$pt] } else { $en }
        }
        $descricao = $descricao.Replace('"', '\"')
        $bloco = '{0:X4}04B0' -f $lang
        $rc += @"

LANGUAGE $($lang -band 0x3ff), $($lang -shr 10)
VS_VERSION_INFO VERSIONINFO
FILEVERSION 1,0,0,0
PRODUCTVERSION 1,0,0,0
FILEOS VOS_NT_WINDOWS32
FILETYPE $(if ($ext -eq 'dll') { 'VFT_DLL' } else { 'VFT_APP' })
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "$bloco"
    BEGIN
      VALUE "CompanyName", "WacOS"
      VALUE "Comments", "https://github.com/renzyxx/WacOS"
      VALUE "LegalCopyright", "Copyright (c) 2026 renzyxx. All rights reserved."
      VALUE "FileDescription", "$descricao"
      VALUE "FileVersion", "1.0.0.0"
      VALUE "InternalName", "$nome"
      VALUE "OriginalFilename", "$nome.$ext"
      VALUE "ProductName", "WacOS"
      VALUE "ProductVersion", "1.0.0.0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", $lang, 1200
  END
END
"@
    }
    [IO.File]::WriteAllText((Join-Path $Out "$nome.rc"), $rc, [Text.UTF8Encoding]::new($false))
}
Write-Host "recursos gerados em $Out"
