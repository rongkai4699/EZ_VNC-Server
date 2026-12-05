<div align="right">
<details>
<summary>Language · 繁體中文</summary>
<a href="README.md">繁體中文</a> · <a href="README.en.md">English</a>
</details>
</div>

# EZ_VNC-Server

Windows x64 的可攜式遠端桌面服務，以 UltraVNC 1.8.3.1 為桌面核心，提供遠端畫面、鍵盤滑鼠控制。搭配 EZ_VNC-Viewer 時，可在通過 VNC 驗證後自動傳送遠端 Windows 的系統播放聲音。

**[下載 Windows 安裝檔](https://github.com/rongkai4699/EZ_VNC-Server/releases/latest/download/EZ_VNC-Server-Setup-win-x64.exe)** · [便攜 ZIP](https://github.com/rongkai4699/EZ_VNC-Server/releases/latest/download/EZ_VNC-Server-win-x64.zip) · [Releases 與 SHA-256](https://github.com/rongkai4699/EZ_VNC-Server/releases) · [建置狀態](https://github.com/rongkai4699/EZ_VNC-Server/actions/workflows/release.yml)

安裝檔需系統管理員權限，並會建立開始功能表捷徑。服務在程式內按「啟動」時才註冊。更新前請先停止服務；若曾註冊服務，解除安裝前請在程式內按「刪除服務」。原安裝資料夾的設定會保留。

![Server 管理介面顯示服務狀態、IP、VNC 埠、密碼欄位及音訊埠](docs/screenshots/main-window.jpg)

*畫面中的 IP 和密碼為示範值。*

表單右上角可選擇 **繁體中文** 或 **English**。預設為繁體中文，切換後會自動儲存並在下次開啟時套用。升級時可保留 `Data/ui-language.txt` 以沿用設定。

## 功能

- 使用 UltraVNC 桌面核心提供遠端畫面與輸入。
- VNC 登入成功或連線中斷時，在伺服器端 Windows 桌面的右下角顯示通知。通知使用 Server 的語言設定，並遵循 Windows 通知設定。
- 與 EZ_VNC-Viewer 配對時，可在通過 VNC 驗證後自動接收 Server 的系統播放聲音。
- 透過 Windows 服務管理桌面與音訊，控制台提供啟動、停止、刪除服務及日誌。

## UltraVNC 核心與用戶端相容性

桌面畫面和輸入由官方 **UltraVNC 1.8.3.1** 核心（`winvnc.exe`）提供，EZ_VNC 的 Windows 服務則處理對外 VNC 連線及音訊。 [UltraVNC 上游原始碼](https://github.com/ultravnc/UltraVNC/commit/92bb19b9eb01b043bf84172dfa493cd7b9341076)

UltraVNC Viewer 與其他能協商標準 RFB 和 VNC 密碼驗證的用戶端可使用基本畫面與控制。第三方 Viewer 的相容性取決於版本、驗證和加密設定。EZ_VNC 系統音訊功能需搭配 EZ_VNC-Viewer。 [RFB 協定](https://datatracker.ietf.org/doc/html/rfc6143)

## 系統音訊

搭配 [EZ_VNC-Viewer](https://github.com/rongkai4699/EZ_VNC-Viewer) 且 Server 已啟用音訊時，Viewer 在 VNC 登入成功後自動播放遠端 Windows 的系統聲音。音訊為 Server 到 Viewer 的單向播放，來源是 Server 的預設輸出裝置。

- 直接連線時，Viewer 須能連到 Server 的桌面 TCP 埠（預設 `5900`）與音訊 TCP 埠（預設 `5910`）。音訊埠會在驗證後自動告知 Viewer。
- 經由 Gateway／Agent／UltraVNC Mode I Repeater 時，Viewer 從同一個 Gateway 入口分別開啟桌面和音訊連線。Repeater 須能連到 Server 的這兩個埠。

## 快速部署

1. 解壓縮 ZIP 並執行 `EZ_VNC-Server.exe`，首次開啟會自動建立含隨機 VNC 密碼的 `config.json`。
2. 可在視窗查看或修改 VNC 密碼，再按「啟動」並依 Windows UAC 提示授權。
3. 從 EZ_VNC-Viewer 新增 Server 主機及 VNC 連線埠，使用剛設定的密碼連線。

| 連線 | 預設 TCP 埠 |
| --- | --- |
| VNC 桌面 | `5900` |
| 系統音訊 | `5910`，用於與 EZ_VNC-Viewer 配對並啟用音訊的情況 |

升級前先停止服務。更新時保留 `config.json` 和 `Data`。控制台操作、相容性與更新紀錄見 [README.txt](README.txt)。

## 本機建置與發佈

需要 Rust stable MSVC、Visual Studio 2022 C++ 工具、Windows SDK、Python 3.11 以上。

~~~powershell
python scripts/build_release.py
~~~

完成後，Windows x64 ZIP、SHA-256 清單和原生核心來源封存會寫入 `Release/packages/`。推送 `v*` 版本標籤會觸發 GitHub Actions，測試和建置成功後發佈對應的 Release。手動建置的產物可從該次 Actions 的 Artifacts 下載。

桌面程式位於 [Source/Suite](Source/Suite)，UltraVNC 原生核心的來源和授權位於 [Source/ThirdParty](Source/ThirdParty)。

## 相關專案

[EZ_VNC-Viewer](https://github.com/rongkai4699/EZ_VNC-Viewer) · [EZ_VNC-Gateway](https://github.com/rongkai4699/EZ_VNC-Gateway) · [EZ_VNC-Agent](https://github.com/rongkai4699/EZ_VNC-Agent)

## 授權與作者

EZ_VNC 自有程式碼採用 **GNU General Public License v3.0（GPL-3.0-only）**，允許商業使用、修改與再散布。散布時須依 GPL v3 保留版權及授權聲明，並依條款提供對應原始碼。原始專案作者署名為 **rongkai** (`rongkai4699`)。第三方元件依各自的授權條款提供。 [授權全文](LICENSE) · [作者與第三方聲明](NOTICE)

Windows 下載套件包含 `LICENSE`、`NOTICE` 與 `SOURCE-CODE.txt`。GitHub Release 提供對應版本的原始碼下載與隨附原生元件的來源檔案。 UltraVNC 及其衍生核心保留上游 GPL v3 條款。其他相依套件的授權列在下載套件的 `Licenses/` 中。
