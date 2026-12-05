<div align="right">
<details>
<summary>Language · English</summary>
<a href="README.md">繁體中文</a> · <a href="README.en.md">English</a>
</details>
</div>

# EZ_VNC-Server

A portable Windows x64 remote desktop server built on the UltraVNC 1.8.3.1 desktop engine. It provides screen sharing and keyboard and mouse control. With EZ_VNC-Viewer, it can also stream Windows system playback audio after VNC authentication.

**[Download Windows setup](https://github.com/rongkai4699/EZ_VNC-Server/releases/latest/download/EZ_VNC-Server-Setup-win-x64.exe)** · [Portable ZIP](https://github.com/rongkai4699/EZ_VNC-Server/releases/latest/download/EZ_VNC-Server-win-x64.zip) · [Releases and SHA-256](https://github.com/rongkai4699/EZ_VNC-Server/releases) · [Build status](https://github.com/rongkai4699/EZ_VNC-Server/actions/workflows/release.yml)

Setup requires administrator privileges and adds a Start menu shortcut. Choose Start in the manager to register the service. Stop the service before upgrading. If you registered it, choose Delete service before uninstalling. Setup preserves configuration in the installation directory.

![EZ_VNC-Server window with the English language option selected](docs/screenshots/main-window.en.jpg)

Choose **繁體中文** or **English** from the top-right menu. Traditional Chinese is the default. Your choice applies immediately and is restored the next time you open the application. Keep `Data/ui-language.txt` when upgrading to retain the setting.

## Features

- The UltraVNC core provides remote desktop display and keyboard and mouse input.
- Windows displays a notification on the server desktop after a VNC login succeeds and when that session disconnects. Notifications use the Server's selected display language and follow Windows notification settings.
- When paired with EZ_VNC-Viewer, the Server can send system audio after VNC authentication.
- The control panel starts, stops, and removes the Windows services and opens logs.

## UltraVNC engine and client compatibility

The official **UltraVNC 1.8.3.1** engine (`winvnc.exe`) supplies the remote desktop and input handling. The EZ_VNC Windows service handles external VNC connections and audio. [UltraVNC upstream source](https://github.com/ultravnc/UltraVNC/commit/92bb19b9eb01b043bf84172dfa493cd7b9341076)

UltraVNC Viewer and other viewers that negotiate standard RFB and VNC password authentication can use the basic desktop and controls. Third-party client compatibility depends on version, authentication, and encryption settings. EZ_VNC system audio requires EZ_VNC-Viewer. [RFB protocol](https://datatracker.ietf.org/doc/html/rfc6143)

## System audio

When Server audio is enabled, [EZ_VNC-Viewer](https://github.com/rongkai4699/EZ_VNC-Viewer) plays audio from the remote Windows machine after successful VNC authentication. Audio is a one-way stream from the Server's default playback device to the Viewer.

- On direct connections, the Viewer needs access to the Server's desktop TCP port (default `5900`) and audio TCP port (default `5910`). The Server advertises the audio port after authentication.
- Through Gateway, Agent, and UltraVNC Mode I Repeater, the Viewer opens separate desktop and audio connections through the same Gateway entry point. The Repeater needs access to both Server ports.

## Quick start

1. Extract the ZIP and open `EZ_VNC-Server.exe`. The first launch creates `config.json` with a random VNC password.
2. View or change the VNC password in the window, then start the service and approve the Windows UAC prompt.
3. In EZ_VNC-Viewer, add the Server hostname and VNC port, then connect with the password you set.

| Connection | Default TCP port |
| --- | --- |
| VNC desktop | `5900` |
| System audio | `5910` when paired with EZ_VNC-Viewer and audio is enabled |

Stop the service before upgrading and retain `config.json` and `Data`. See [README.txt](README.txt) for controls, compatibility details and the changelog in Traditional Chinese.

## Build and release

Requires the stable Rust MSVC toolchain, Visual Studio 2022 C++ tools, the Windows SDK, Python 3.11 or later.

~~~powershell
python scripts/build_release.py
~~~

The Windows x64 ZIP, SHA-256 manifest and applicable native source archives are written to `Release/packages/`. Pushing a `v*` tag triggers GitHub Actions to test, build, and publish a release. Manually started builds are available as Actions artifacts.

The desktop application is in [Source/Suite](Source/Suite), with the UltraVNC native sources and license notices in [Source/ThirdParty](Source/ThirdParty).

## Related projects

[EZ_VNC-Agent](https://github.com/rongkai4699/EZ_VNC-Agent) · [EZ_VNC-Gateway](https://github.com/rongkai4699/EZ_VNC-Gateway) · [EZ_VNC-Viewer](https://github.com/rongkai4699/EZ_VNC-Viewer)

## License and attribution

EZ_VNC's own code is licensed under the **GNU General Public License, version 3 only (GPL-3.0-only)**. Commercial use, modification, and redistribution are allowed. Preserve the copyright and license notices when redistributing and provide Corresponding Source as required by GPLv3. The original project author is **rongkai** (`rongkai4699`). Third-party components retain their applicable licenses. [License](LICENSE) · [Attribution and third-party notices](NOTICE)

The Windows ZIP includes `LICENSE`, `NOTICE`, and `SOURCE-CODE.txt`. GitHub Releases provide source downloads for the matching version and source archives for the bundled native components. UltraVNC and its derivative components retain their upstream GPLv3 terms. Other dependency notices are included in the ZIP under `Licenses/`.
