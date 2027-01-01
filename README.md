# SavvyCAN-RS

**繁體中文** | [English](README.en.md)

以 Rust + egui 重寫的 SavvyCAN 替代品：透過 **GVRET** 協定（序列埠 / TCP）連接既有的 ESP32 系列 CAN 介面，即時顯示 CAN 訊框、錄製與重播記錄檔、並可手動送出訊框。

設計目標是能直接連上已經能與 SavvyCAN 溝通的 ESP32 / ESP32-C5 / ESP32-C6 / ESP32-S3 板子（執行 ESP32RET 或相容 GVRET 韌體），不需要重新燒錄。

> 本專案不包含 SavvyCAN（GPLv3）的原始碼；GVRET 協定與記錄檔格式是依公開的協定行為重新實作。

---

## 功能一覽

- **連線**
  - TCP / WiFi：預設 `192.168.4.1:23`（ESP32RET 的 AP 模式位址，可自行修改）
  - Serial / USB：列出系統序列埠（macOS 自動優先顯示 `/dev/cu.*`），預設 1 000 000 baud、8N1、無流量控制、DTR/RTS 低電位，開啟後等待 3 秒才送 handshake（與 SavvyCAN ESP32 模式相同）
  - 自動 GVRET handshake、每 250 ms keepalive（`F1 09`）、裝置資訊 / 匯流排參數 / 匯流排數量解析
- **即時訊框表**
  - 虛擬化表格（只繪製可見列，可承受大量訊框；記憶體環形緩衝上限 1 000 000 筆，超過自動丟棄最舊資料並計數）
  - 欄位：`#`、`Time (s)`、`ID`、`Type (11/29)`、`Bus`、`Dir (Rx/Tx)`、`DLC`、`Data`
  - 依 ID 精確過濾（十六進位，如 `1A0`、`0x1A0`、`18FF50E5`）
  - `Follow tail` 自動跟隨最新訊框；`Pause capture` 暫停寫入表格（錄影仍持續）
  - 統計：Frames/s、緩衝筆數、可見列數、已擷取數、Unique ID 數、緩衝丟棄數、暫停期間丟棄數
- **錄製**
  - 可選 CRTD（SavvyCAN 原生）、SavvyCAN CSV、candump 三種格式
  - 邊錄邊寫（256 KB 緩衝、每 500 ms flush），CRTD 檔頭於第一筆訊框時寫入
- **重播**
  - 開啟 SavvyCAN CRTD、SavvyCAN 原生 CSV（v1/v2）、candump（含 `-L` 與人類可讀格式），自動偵測格式
  - 依真實時間重播，速度可選 0.25× ~ 64×；支援 Play / Pause / Stop / Replay again，可中途暫停再繼續
- **手動送訊框**
  - 輸入 ID（11/29 bit 自動判斷，可勾 Extended）、Bus 0–3、Data（`DE AD BE EF`、`DEADBEEF`、`0xDE,0xAD` 皆可）
- **裝置資訊面板**
  - GVRET build、回報的匯流排數、各匯流排速度 / listen-only、CAN FD 能力狀態、裝置時鐘
- **外觀主題**
  - 右上角 `Theme:` 可選 **System**（跟隨系統）、**Light**（淺色）、**Dark**（深色），即時切換
  - 最後選擇會記住，下次啟動自動套用
  - 整個介面一起連動：工具列、側欄、**資料表格區背景／條紋列／文字**、對話框、狀態列；狀態文字（連線中／已連線／錯誤／REC／REPLAY）的顏色會依明暗主題自動調整對比
- **App 圖示**
  - 透明背景的向量圖示：生鏽的罐頭 + 前方一支放大鏡
  - 提供 16–1024 px PNG、macOS `icon.icns`、Windows `icon.ico`，並在 macOS / Linux / Windows 上顯示（詳見「App 圖示與各平台顯示」）

---

## 建置與執行

需求：Rust 1.80 以上（開發時使用 1.101.0）、macOS / Linux / Windows 桌面環境。

```sh
# 除錯建置（dev profile 已開 opt-level 1，deps 為 2）
cargo build

# 執行
cargo run -p savvy-rs

# 或發行版（啟動較快、檔案較小）
cargo run -p savvy-rs --release
```

第一次編譯 eframe / egui 約需數分鐘（本次環境約 10 分鐘）；之後增量編譯約 20 秒。

執行測試：

```sh
cargo test --workspace
```

目前 24 個測試全數通過（`can-core` 14 個、`savvy-rs` 10 個），包含主題切換偏好、實際套用 egui 視覺樣式，以及內嵌 App 圖示 PNG 的驗證。

---

## 使用方式

### 連接 ESP32 板子

1. **WiFi / TCP**：板子進入 AP 模式後連上它的熱點（通常為 `192.168.4.1`），在上方 `GVRET link` 選 `TCP / WiFi`、Host `192.168.4.1`、Port `23`，按 **Connect**。
2. **USB / Serial**：插上板子，選 `Serial / USB`，按 **Refresh** 後從下拉選單挑選序列埠（例如 `/dev/cu.usbserial-0001`、`/dev/cu.usbmodem*`、`/dev/cu.wchusbserial*`），Baud 保持 `1000000`，按 **Connect**。
   - 開啟序列埠後會等待 3 秒並將 DTR/RTS 設為低，避免板子被重置；若連線失敗請確認沒有其他程式（如 SavvyCAN）佔用埠。
3. 連線成功後狀態列顯示 `Connected to ...`，表格開始出現訊框，右側 `Device` 面板會顯示 GVRET 版本與匯流排資訊。
4. 按 **Disconnect** 會通知背景執行緒關閉，約 20–50 ms 內結束。

> 沒有實體板子時，可用內附的 `samples/demo.crtd` 以 **Open log...** 測試表格與重播功能。

### 切換淺色／深色模式

在視窗上方連線列最右側的 `Theme:` 下拉選單選擇：

- **Dark**：深色（預設，原本的外觀）
- **Light**：淺色
- **System**：跟隨 macOS / Windows 的系統外觀設定

切換後整個介面（工具列、**資料表格區域**、側欄、對話框、狀態列）立即套用新主題。表格區域的背景使用主題的 `panel_fill` 繪製，視窗 clear color 也依目前主題的 `panel_fill` 回傳（覆寫 eframe 預設固定深色的 `clear_color`），因此淺色模式下表格背景、奇偶列條紋與文字都會跟著變成淺色系。選擇會存在 eframe 的設定檔中，下次開啟時沿用。

### 錄製

上方 `Record:` 選擇格式，按 **Record** 選擇存檔位置，開始後右側會顯示紅色 `REC` 與已寫入筆數；按 **Stop recording** 會 flush 並關閉檔案。即使尚未連線，重播中的訊框也會被錄下。

### 重播

按 **Open log...** 選擇 `.crtd` / `.csv` / `.log` 檔，會清空目前表格並立即開始以 1× 速度重播；可調整速度、暫停、停止或重播。重播期間仍可同時接收即時連線訊框。

### 手動送訊框

在右側 `Send frame` 填入 ID、Extended、Bus、Data，按 **Send**（未連線時停用）。送出結果顯示於底部狀態列。

---

## App 圖示與各平台顯示

圖示設計：一顆生鏽的鐵罐（灰色金屬罐身、表面橘褐色鏽斑與鏽點、頂部拉環），前方有一支藍色鏡框、金色頸環、藍色握柄的放大鏡。鏽只表現在罐頭表面，沒有流下或溢出罐外的鏽水；放大鏡的鏡片是半透明且中空的鏡框，可以直接透過鏡片看到後面的罐身、罐緣與鏽斑。背景完全透明，只留下罐頭與放大鏡。

### 圖示檔案

| 路徑 | 用途 |
| --- | --- |
| `assets/icons/icon.svg` | 向量原始檔（1024×1024 viewBox，透明背景），所有圖示的來源 |
| `assets/icons/png/icon_{16,24,32,48,64,128,256,512,1024}x….png` | 各解析度透明 PNG；Linux hicolor、內嵌視窗圖示、文件用 |
| `assets/icons/icon.icns` | macOS 應用程式圖示（16–1024，含 @2x） |
| `assets/icons/icon.ico` | Windows 多解析度圖示（16、24、32、48、64、128、256） |

### 各平台如何顯示

- **所有平台（視窗／工作列圖示）**：`crates/app/src/main.rs` 以 `include_bytes!` 內嵌 `icon_256x256.png`，透過 `eframe::icon_data::from_png_bytes` 解碼後傳給 `ViewportBuilder::with_icon`。Linux（X11/Wayland）與 Windows 的視窗、工作列、Alt-Tab 會顯示這個圖示。
- **macOS（Finder／Dock）**：winit 在 macOS 不支援視窗圖示，Dock 圖示來自 `.app` 包的 `Contents/Resources/icon.icns`。執行：
  ```sh
  ./scripts/package-macos.sh          # 預設 release build；PROFILE=debug 可用除錯版
  open dist/SavvyCAN-RS.app
  ```
  會產生 `dist/SavvyCAN-RS.app`（`Contents/Info.plist` 來自 `packaging/macos/Info.plist`，含 `CFBundleIconFile = icon.icns`，並做 ad-hoc 簽章）。放進 `/Applications` 後 Finder 與 Dock 都會顯示圖示。`dist/` 已列入 `.gitignore`。
- **Linux（桌面選單／Dock）**：
  ```sh
  ./scripts/install-linux.sh          # 需在 Linux 上執行（使用 GNU install -D）
  ```
  會把執行檔裝到 `~/.local/bin/savvy-rs`、把 16–512 PNG 裝到 `~/.local/share/icons/hicolor/<N>x<N>/apps/savvy-rs.png`，並安裝 `packaging/linux/savvy-rs.desktop`（`Icon=savvy-rs`）。也可用 `PREFIX=/usr/local` 指定前綴。
- **Windows（檔案總管中的 .exe 圖示，選用）**：執行時的工作列圖示已由 `with_icon` 提供；若想連 `.exe` 在檔案總管也顯示圖示，可用 [rcedit](https://github.com/electron/rcedit) 或把 `icon.ico` 編成資源嵌入：
  ```bat
  rcedit target\release\savvy-rs.exe --set-icon assets\icons\icon.ico
  ```

### 重新產生圖示

修改 `assets/icons/icon.svg` 後執行：

```sh
./scripts/make-icons.sh
```

需求：`rsvg-convert`（librsvg）、ImageMagick 7（`magick`，產生 `.ico`）、macOS 的 `iconutil`（產生 `.icns`，非 macOS 會略過並提示）。腳本會重新輸出所有 PNG、`icon.ico`、`icon.icns`。

---

## 專案結構

```
.
├── Cargo.toml                  # workspace 設定與 profile
├── samples/demo.crtd           # 範例記錄檔（478 筆，約 6 秒）
├── assets/icons/               # App 圖示：icon.svg、png/、icon.icns、icon.ico
├── packaging/                  # 各平台打包素材（macOS Info.plist、Linux .desktop）
├── scripts/                    # make-icons.sh、package-macos.sh、install-linux.sh
└── crates/
    ├── can-core/               # 不依賴 GUI 的核心函式庫
    │   └── src/
    │       ├── lib.rs
    │       ├── frame.rs        # Frame 型別（id、extended、bus、timestamp_us、data、len、is_tx）
    │       ├── gvret.rs        # GVRET 編解碼器、DeviceClock、DeviceMessage
    │       └── log.rs          # CRTD / SavvyCAN CSV / candump 讀寫與格式偵測
    └── app/                    # 桌面應用（執行檔 savvy-rs）
        └── src/
            ├── main.rs         # eframe 啟動設定、內嵌視窗圖示
            ├── transport.rs    # TCP / Serial 背景執行緒、handshake、keepalive、ConnEvent
            └── app.rs          # egui UI、FrameStore、Recorder、Replay
```

### 執行緒模型

- UI 執行緒：eframe 的 `App::logic` 負責輪詢事件（`poll`）與請求重繪，`App::ui` 只畫介面與處理按鈕。
- 連線執行緒（`transport.rs`）：每條連線一個執行緒，阻塞式讀取（TCP 讀取逾時 20 ms、序列埠逾時 20 ms），迴圈中：
  1. 取出 UI 送來的 `SendFrame` / `Shutdown` 命令
  2. 每 250 ms 送一次 keepalive `F1 09`
  3. 讀資料 → `Decoder::push` → 以 `Channel`（`std::sync::mpsc`）送回 UI 事件
- 沒有 async runtime，也沒有額外執行緒。

---

## GVRET 協定實作細節

| 項目 | 實作 |
| --- | --- |
| Handshake（host→device） | `E7 E7 F1 0C F1 06 F1 07 F1 01 F1 09` |
| Keepalive（host→device） | `F1 09`，每 250 ms；裝置回 `F1 09 DE AD` |
| 裝置→host 訊框 | `F1 00 ts[4]LE id[4]LE(bit31=extended) (bus<<4\|len) data[len] 0x00` |
| host→裝置 訊框 | `F1 00 id[4]LE bus len data[len] 0x00` |
| 匯流排數回覆 | `F1 0C <n>`；若 n > 2，host 送 `F1 0D` 取得延伸匯流排資訊（本版僅解析、顯示於裝置資訊，訊框照常以 bus 欄位顯示） |
| 裝置資訊 | `F1 07` + 8 bytes |
| 匯流排參數 | `F1 0B` + 12 bytes × 2 |
| CAN FD 設定 | `F1 0E` + `3 + 5*n` bytes（解析後僅顯示能力，FD 訊框不匯入表格） |
| CAN FD 訊框 | `F1 14` 會被解析以保持串流同步，但忽略內容（TWAI 僅經典 CAN） |

- **即時時間戳**：裝置時鐘為 32-bit 微秒、會溢位。`DeviceClock` 負責處理 wrap-around，並把時間重設為「相對於第一個訊框」（第一筆為 0）。重播記錄檔則保留檔案內原始時間戳。
- 解碼器可容忍串流中的雜訊位元組（尋找 `F1` 開頭並驗證長度），也處理 TCP 分段 / 黏包。
- 裝置端 3 秒內沒有回覆 keepalive 時，會在狀態列提示一次，但不會自動斷線（避免誤判慢速裝置）。
- TCP 對端關閉連線（EOF）會立即回報 `Disconnected`，不會空轉。

---

## 記錄檔格式

### CRTD（SavvyCAN 原生）

```
0.000000 CXX GVRET-PC Reverse Engineering Tool Output V0.1.0
0.000000 1R11 00000123 DE AD BE EF 
0.500000 2T29 18FF50E5 01 02 03 04 05 06 07 08 
```

- 標頭行的時間為第一筆訊框的時間。
- 資料行：`秒(6位小數) <bus+1><R|T><11|29> <8位十六進位ID> <byte 十六進位 + 空格>...`（最後一個 byte 後也有一個空格）。
- 讀取時也接受 `R29`、`T11` 等沒有匯流排數字的形式，以及整數微秒時間。

### SavvyCAN 原生 CSV

```
Time Stamp,ID,Extended,Dir,Bus,LEN,D1,D2,D3,D4,D5,D6,D7,D8
0,00000123,false,Rx,0,4,DE,AD,BE,EF,00,00,00,00
500000,18FF50E5,true,Tx,1,8,01,02,03,04,05,06,07,08
```

- 時間為微秒整數（讀取時也容忍浮點秒）。
- 讀取時同時支援沒有 `Dir` 欄位的 v1 標頭。
- Data 固定輸出 8 個 byte，不足補 `00`。

### candump

```
(1700000000.123456) can0 123#DEADBEEF
(1700000000.123600) can1 18FF50E5#0102
(1700000000.123700) can0 10F#
can0  100   [2]  11 22
```

- 支援 `-L` 風格、`#R` 遠端訊框（視為 0 byte）、人類可讀格式。
- 介面名稱最後的數字作為 bus（`can1` → 1，`vcan0` → 0）。
- 沒有人類可讀時間戳的行，以「上一行 + 1000 µs」合成。
- candump 沒有方向欄位，讀入時一律視為 Rx。

---

## 已知限制與後續擴充

- 焦點是 **經典 CAN（11/29 bit、0–8 bytes）**；CAN FD 訊框目前僅同步略過，不顯示。
- GVRET 的「設定匯流排速度」、「線上韌體更新」、「SD 記錄控制」等進階指令尚未提供 UI；核心已具備編碼函式（如 `encode_get_ext_buses`、`encode_get_fd_settings` 等皆已有），可依需求擴充。
- 尚無 DBC 訊號解碼、繪圖（Graphing）、腳本（Scripting）與流量產生器。
- 匯流排速度等參數只能在韌體端設定，本工具僅顯示裝置回報值。
- 即時時間戳為相對於第一筆訊框的時間，不是絕對 wall-clock 時間。
- 表格上限 1 000 000 筆；若需更長的錄製請直接使用錄影功能（寫入磁碟，不受記憶體限制）。
- 序列埠不支援硬體/軟體流量控制（與 ESP32RET 建議設定一致）。

### 如何擴充

- **新增記錄格式**：在 `crates/can-core/src/log.rs` 增加 `LogFormat` 變體、writer 與 parser，更新 `detect_format` 與 `save_writer`／`load_reader`。
- **新增 GVRET 指令**：在 `crates/can-core/src/gvret.rs` 增加編碼函式與 `DeviceMessage` 變體；在 `crates/app/src/transport.rs` 的 `run` 迴圈轉成 `ConnEvent`；在 `app.rs` 的 `ui_side` 顯示。
- **新增 UI 功能**：狀態集中於 `App`（`app.rs`）；`FrameStore` 可獨立測試。新的側欄面板可加在 `ui_side`，工具列列加在 `ui_capture_row`。

---

## 授權與致謝

- 協定與檔案格式知識來自 SavvyCAN 與 ESP32RET 的公開行為；本專案程式碼為獨立實作。
- UI 使用 [egui / eframe](https://github.com/emilk/egui)，序列埠使用 [serialport](https://github.com/serialport/serialport-rs)，檔案對話框使用 [rfd](https://github.com/PolyMeilex/rfd)。
