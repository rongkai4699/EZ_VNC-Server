<div align="right">
<details>
<summary>Language · 繁體中文</summary>
<a href="README.md">繁體中文</a> · <a href="README.en.md">English</a>
</details>
</div>

# VNC123-Server

Windows x64 的可攜式 VNC 桌面服務，支援遠端畫面、鍵盤滑鼠控制及與 VNC123-Viewer 配對的系統音訊。

**[下載 Windows x64](https://github.com/s46991555/VNC123-Server/releases/latest/download/VNC123-Server-win-x64.zip)** · [Releases 與 SHA-256](https://github.com/s46991555/VNC123-Server/releases) · [建置狀態](https://github.com/s46991555/VNC123-Server/actions/workflows/release.yml)

![Server 管理介面顯示服務狀態、IP、VNC 埠、密碼欄位及音訊埠](docs/screenshots/main-window.jpg)

*畫面中的 IP 和密碼為示範值。*

表單右上角可選擇 **繁體中文** 或 **English**。預設為繁體中文，切換後會自動儲存並在下次開啟時套用。升級時可保留 `Data/ui-language.txt` 以沿用設定。

## 功能

- 使用 UltraVNC 桌面核心提供遠端畫面與輸入。
- 與 VNC123-Viewer 配對時，可在通過 VNC 驗證後自動接收 Server 的系統播放聲音。
- 透過 Windows 服務管理桌面與音訊，控制台提供啟動、停止、刪除服務及日誌。

## 快速部署

1. 解壓縮完整資料夾，將 `config.example.json` 複製為 `config.json`。
2. 在 `config.json` 設定專用的 VNC 密碼，執行 `VNC123-Server.exe`，再依 Windows UAC 提示啟動服務。
3. 從 VNC123-Viewer 新增 Server 主機及 VNC 連線埠，使用剛設定的密碼連線。

| 連線 | 預設 TCP 埠 |
| --- | --- |
| VNC 桌面 | `5900` |
| 系統音訊 | `5910`，用於與 VNC123-Viewer 配對並啟用音訊的情況 |

升級前先停止服務。更新時保留 `config.json` 和 `Data`。控制台操作、相容性與更新紀錄見 [README.txt](README.txt)。

## 本機建置與發佈

需要 Rust stable MSVC、Visual Studio 2022 C++ 工具、Windows SDK、Python 3.11 以上。

~~~powershell
python scripts/build_release.py
~~~

完成後，Windows x64 ZIP、SHA-256 清單和原生核心來源封存會寫入 `Release/packages/`。推送 `v*` 版本標籤會觸發 GitHub Actions，測試和建置成功後發佈對應的 Release。手動建置的產物可從該次 Actions 的 Artifacts 下載。

桌面程式位於 [Source/Suite](Source/Suite)，UltraVNC 原生核心的來源和授權位於 [Source/ThirdParty](Source/ThirdParty)。

## 相關專案

[VNC123-Viewer](https://github.com/s46991555/VNC123-Viewer) · [VNC123-Gateway](https://github.com/s46991555/VNC123-Gateway) · [VNC123-Agent](https://github.com/s46991555/VNC123-Agent)
