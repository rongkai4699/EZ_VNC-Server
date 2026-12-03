<div align="right">
<details>
<summary>Language · English</summary>
<a href="README.md">繁體中文</a> · <a href="README.en.md">English</a>
</details>
</div>

# VNC123-Server

A portable Windows x64 VNC desktop server for remote display, keyboard and mouse control, and system audio when paired with VNC123-Viewer.

**[Download Windows x64](https://github.com/s46991555/VNC123-Server/releases/latest/download/VNC123-Server-win-x64.zip)** · [Releases and SHA-256](https://github.com/s46991555/VNC123-Server/releases) · [Build status](https://github.com/s46991555/VNC123-Server/actions/workflows/release.yml)

![VNC123-Server window with the English language option selected](docs/screenshots/main-window.en.jpg)

Choose **繁體中文** or **English** from the top-right menu. Traditional Chinese is the default. Your choice applies immediately and is restored the next time you open the application. Keep `Data/ui-language.txt` when upgrading to retain the setting.

## Features

- The UltraVNC core provides remote desktop display and keyboard and mouse input.
- When paired with VNC123-Viewer, the Server can send system audio after VNC authentication.
- The control panel starts, stops, and removes the Windows services and opens logs.

## Quick start

1. Extract the ZIP and open `VNC123-Server.exe`. The first launch creates `config.json` with a random VNC password.
2. View or change the VNC password in the window, then start the service and approve the Windows UAC prompt.
3. In VNC123-Viewer, add the Server hostname and VNC port, then connect with the password you set.

| Connection | Default TCP port |
| --- | --- |
| VNC desktop | `5900` |
| System audio | `5910` when paired with VNC123-Viewer and audio is enabled |

Stop the service before upgrading and retain `config.json` and `Data`. See [README.txt](README.txt) for controls, compatibility details and the changelog in Traditional Chinese.

## Build and release

Requires the stable Rust MSVC toolchain, Visual Studio 2022 C++ tools, the Windows SDK, Python 3.11 or later.

~~~powershell
python scripts/build_release.py
~~~

The Windows x64 ZIP, SHA-256 manifest and applicable native source archives are written to `Release/packages/`. Pushing a `v*` tag triggers GitHub Actions to test, build, and publish a release. Manually started builds are available as Actions artifacts.

The desktop application is in [Source/Suite](Source/Suite), with the UltraVNC native sources and license notices in [Source/ThirdParty](Source/ThirdParty).

## Related projects

[VNC123-Agent](https://github.com/s46991555/VNC123-Agent) · [VNC123-Gateway](https://github.com/s46991555/VNC123-Gateway) · [VNC123-Viewer](https://github.com/s46991555/VNC123-Viewer)
