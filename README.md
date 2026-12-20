<div align="center">

<img src="docs/logo-256.png" alt="WacOS logo" width="128" height="128">

# WacOS

**macOS on top of Windows 11: menu bar, Dock, Finder, Spotlight, Control Center and Liquid Glass, in native Rust.**

[![Stars](https://img.shields.io/github/stars/renzyxreal/WacOS?style=flat&logo=github&label=Stars)](https://github.com/renzyxreal/WacOS/stargazers)
[![Downloads](https://img.shields.io/github/downloads/renzyxreal/WacOS/total?style=flat&logo=github&label=Downloads)](https://github.com/renzyxreal/WacOS/releases)
[![Forks](https://img.shields.io/github/forks/renzyxreal/WacOS?style=flat&logo=github&label=Forks)](https://github.com/renzyxreal/WacOS/forks)
[![Latest build](https://img.shields.io/github/v/release/renzyxreal/WacOS?style=flat&label=Build)](https://github.com/renzyxreal/WacOS/releases/latest)
[![Also on GitLab](https://img.shields.io/badge/also_on-GitLab-FC6D26?style=flat&logo=gitlab&logoColor=white)](https://gitlab.com/renzyx/WacOS)
![Windows 11](https://img.shields.io/badge/Windows-11-0078D4?style=flat&logo=windows11&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-native-B7410E?style=flat&logo=rust&logoColor=white)

[![Download WacOS](https://img.shields.io/badge/DOWNLOAD-WacOS_for_Windows_11-0A84FF?style=for-the-badge&logo=windows11&logoColor=white)](https://github.com/renzyxreal/WacOS/releases/latest)
[![Join the WacOS Discord](https://img.shields.io/badge/DISCORD-Join_us-5865F2?style=for-the-badge&logo=discord&logoColor=white)](https://discord.gg/bDVydgSKPv)
[![Buy me a coffee](https://img.shields.io/badge/BUY_ME_A_COFFEE-renzyx-FFDD00?style=for-the-badge&logo=buymeacoffee&logoColor=black)](https://buymeacoffee.com/renzyx)

</div>

![WacOS in its five themes](docs/screenshots/themes.png)

<p align="center"><sub>System 1, Leopard, Sequoia, Tahoe and Golden Gate. Pick one in System Settings &gt; Appearance &gt; Theme.</sub></p>

## What it is

WacOS replaces what you see on Windows 11 with the Mac: the menu bar, the Dock, Finder, Spotlight, Control Center,
Liquid Glass and a set of Mac apps. It runs on top of Windows, so all your apps, games and drivers keep working.

https://github.com/user-attachments/assets/02e58b90-9ccb-4b63-852a-8c0ebd2c3375

## Highlights

- **Themes:** macOS 27 Golden Gate, macOS Tahoe, macOS Sequoia, Mac OS X Leopard and the 1984 System 1. Switching never touches your wallpaper.
- **Real Liquid Glass**, with live refraction over whatever is behind it.
- **Dock, Spotlight, Control Center**, Notification Center, Mission Control, Launchpad and an optional Dynamic Island.
- **Mac title bars, alerts and Open/Save panels** in place of the Windows ones, on your other apps too.
- **Built-in apps:** Finder, System Settings, Notes, Calendar, Music, Photos, Preview, Terminal, Weather, Maps and more.
- **Siri with AI**, using the service you choose with your own key, or a model running on your PC.
- **Native Rust and lightweight:** no Electron, no web views, about 1% of one CPU core at rest.

**New in build 72:** the System 1 theme, liquid spring animations, dynamic wallpapers, Photo Booth, Mac alerts for
every Windows box and SF Symbols in every app. Safari is coming in a later build.

## Install

1. Download `WacOS-build-<N>.zip` from the [latest release](https://github.com/renzyxreal/WacOS/releases/latest) and extract it.
2. Open **`WacOSSetup.exe`** and choose the full WacOS, only the apps, or only the Mac title bars.
3. Pick a theme in **System Settings > Appearance > Theme**.

To switch back to Windows, uninstall from **Settings > Apps > Installed apps > WacOS** (or open `WacOSSetup.exe`
again). Quit anytime with `Ctrl+Alt+Shift+F12`; `Ctrl+Alt+Shift+F11` is the emergency exit that brings Explorer back.

If the cursor stutters over the desktop in Tahoe or Golden Gate, turn off **Real Glass (refraction)** in System
Settings, or turn off AMD FreeSync for `WacOSShell.exe` only ([#425](https://github.com/renzyxreal/WacOS/issues/425)).

## Is it safe?

The full source is in this repository, there's no telemetry or account, and it installs for your user only, with no
services, drivers or administrator rights. The title bar code never loads into games or anything with anti-cheat, and
antivirus warnings are heuristic false positives from what a shell has to do (start at sign-in, keyboard hooks).

## Contributing

Pull requests are welcome: see [CONTRIBUTING.md](CONTRIBUTING.md) (it also covers building), and come say hi on
[Discord](https://discord.gg/bDVydgSKPv).

## Community

<a href="https://www.star-history.com/?repos=renzyxreal%2FWacOS&type=date&legend=top-left">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=renzyxreal/WacOS&type=date&theme=dark&legend=top-left" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=renzyxreal/WacOS&type=date&legend=top-left" />
   <img alt="Star History Chart" src="https://api.star-history.com/chart?repos=renzyxreal/WacOS&type=date&legend=top-left" />
 </picture>
</a>

## Support

WacOS is free and made in my spare time. If you like it, a coffee helps a lot and keeps the updates coming ☕

<a href="https://buymeacoffee.com/renzyx"><img src="https://cdn.buymeacoffee.com/buttons/v2/default-yellow.png" alt="Buy Me a Coffee" height="50"></a>

Starring the repository and sharing it also helps.

## License

**WacOS is source-available, not open source.** Copyright (c) 2026 renzyxx, all rights reserved.
See [LICENSE](LICENSE) for the full terms.

- ✅ You can read the code, build it and run WacOS on your own PCs for personal use, and send pull requests.
- ❌ You can't copy the code (or parts of it) into another project, redistribute WacOS (re-uploads, mirrors,
  repacks, modded builds) or use it commercially without written permission.

Want to use something from WacOS in your own project, or port it? Open an issue and ask first.

Apple's icons, fonts, sounds and wallpapers, and the third-party icon and cursor packs bundled in the release package,
are not covered by the license: they belong to their owners and are included for personal use only.

**Mac lock screen (experimental, `tools\authux`):** built on [AuthUX](https://github.com/world-windows-federation/AuthUX)
by the World Windows Federation and its contributors (wiktorwiktor12, Amrsatrio, rounk-ctrl, AM_Erizur, aubymori,
CatmanFan, LuisYeah1234-hub, Isabella Lulamoon, __haeppy), itself based on the
[ConsoleLogon](https://github.com/world-windows-federation/ConsoleLogon) decompilation. It is a separate program under
**GPL-3.0**, not covered by the WacOS license; its source code (with the Mac-style changes) is attached to each release
that includes it. Thank you to everyone who made it possible.

## Note

Apple, macOS, Finder and related names and icons belong to Apple Inc. This is a personal, non-commercial project
and is not affiliated with Apple. The bundled icons, fonts and sounds are for personal use only.
