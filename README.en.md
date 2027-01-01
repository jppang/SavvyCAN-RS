# SavvyCAN-RS

[繁體中文](README.md) | **English**

A Rust + egui rewrite of SavvyCAN: connect to existing ESP32-series CAN interfaces over the **GVRET** protocol (serial / TCP), view CAN frames live, record and replay log files, and send frames manually.

The goal is to work out of the box with ESP32 / ESP32-C5 / ESP32-C6 / ESP32-S3 boards running ESP32RET or compatible GVRET firmware that already talk to SavvyCAN — no reflashing required.

> This project contains no SavvyCAN (GPLv3) source code; the GVRET protocol and log formats are re-implemented from their publicly documented behavior.

---

## Features

- **Connection**
  - TCP / WiFi: defaults to `192.168.4.1:23` (the ESP32RET AP-mode address, editable)
  - Serial / USB: lists system serial ports (on macOS `/dev/cu.*` is preferred), defaults to 1 000 000 baud, 8N1, no flow control, DTR/RTS low, waits 3 s before sending the handshake (same as SavvyCAN's ESP32 mode)
  - Automatic GVRET handshake, 250 ms keepalive (`F1 09`), device info / bus params / bus count parsing
- **Live frame table**
  - Virtualized table (only visible rows are drawn, so large frame volumes are fine; in-memory ring buffer capped at 1 000 000 frames, oldest dropped and counted)
  - Columns: `#`, `Time (s)`, `ID`, `Type (11/29)`, `Bus`, `Dir (Rx/Tx)`, `DLC`, `Data`
  - Exact ID filter (hex, e.g. `1A0`, `0x1A0`, `18FF50E5`)
  - `Follow tail` auto-scrolls to the newest frame; `Pause capture` stops writing to the table (recording continues)
  - Statistics: Frames/s, buffered count, visible rows, captured count, unique IDs, buffer drops, drops while paused
- **Recording**
  - Choose CRTD (SavvyCAN native), SavvyCAN CSV, or candump
  - Streams to disk while recording (256 KB buffer, flush every 500 ms); the CRTD header is written with the first frame
- **Replay**
  - Opens SavvyCAN CRTD, SavvyCAN native CSV (v1/v2), and candump (`-L` and human-readable forms), with automatic format detection
  - Replays in real time at 0.25× – 64×; Play / Pause / Stop / Replay again, and pausing mid-way can be resumed
- **Manual frame sending**
  - Enter ID (11/29-bit auto-detected, Extended checkbox available), Bus 0–3, Data (`DE AD BE EF`, `DEADBEEF`, `0xDE,0xAD` all accepted)
- **Device info panel**
  - GVRET build, reported bus count, per-bus speed / listen-only, CAN FD capability, device clock
- **Appearance themes**
  - `Theme:` in the top-right can be **System** (follow OS), **Light**, or **Dark**, switched live
  - The choice is persisted and restored on next launch
  - The whole UI follows: toolbar, side panel, **frame-table background / striped rows / text**, dialogs, and status bar; status colors (connecting / connected / error / REC / REPLAY) adjust contrast for light and dark themes
- **App icon**
  - Transparent-background vector icon: a rusty tin can with a magnifying glass in front
  - Ships 16–1024 px PNGs, macOS `icon.icns`, and Windows `icon.ico`, and shows on macOS / Linux / Windows (see "App icon and platform display")

---

## Building and Running

Requirements: Rust 1.80+ (developed with 1.101.0), a macOS / Linux / Windows desktop environment.

```sh
# Debug build (dev profile uses opt-level 1, deps at 2)
cargo build

# Run
cargo run -p savvy-rs

# Or release (faster startup, smaller binary)
cargo run -p savvy-rs --release
```

The first compile of eframe / egui takes several minutes (about 10 minutes in this environment); incremental builds take roughly 20 seconds afterwards.

Run the tests:

```sh
cargo test --workspace
```

All 24 tests pass (`can-core` 14, `savvy-rs` 10), including theme preference handling, actually applying egui visuals, and validation of the embedded app icon PNG.

---

## Usage

### Connecting an ESP32 board

1. **WiFi / TCP**: join the board's AP hotspot (usually `192.168.4.1`), choose `TCP / WiFi` under `GVRET link`, set Host `192.168.4.1` and Port `23`, then press **Connect**.
2. **USB / Serial**: plug in the board, choose `Serial / USB`, press **Refresh** and pick the port (e.g. `/dev/cu.usbserial-0001`, `/dev/cu.usbmodem*`, `/dev/cu.wchusbserial*`), keep Baud at `1000000`, then press **Connect**.
   - After opening the port the app waits 3 s with DTR/RTS held low to avoid resetting the board; if connecting fails, make sure no other program (such as SavvyCAN) is holding the port.
3. Once connected, the status bar shows `Connected to ...`, frames start appearing in the table, and the right-hand `Device` panel shows the GVRET version and bus info.
4. Pressing **Disconnect** notifies the background thread and it exits within about 20–50 ms.

> Without a physical board, use the bundled `samples/demo.crtd` with **Open log...** to try the table and replay.

### Switching light / dark mode

Use the `Theme:` dropdown at the far right of the top connection row:

- **Dark**: dark (default, the original look)
- **Light**: light
- **System**: follow the macOS / Windows system appearance

The whole UI (toolbar, **frame table area**, side panel, dialogs, status bar) switches immediately. The table background uses the theme's `panel_fill`, and the window clear color is returned from the current theme's `panel_fill` too (overriding eframe's fixed dark `clear_color`), so in light mode the table background, alternating rows, and text all turn light. The choice is stored in eframe's settings file and restored on the next launch.

### Recording

Choose a format under `Record:`, press **Record** and pick a save location. While recording, a red `REC` and the written frame count appear on the right; **Stop recording** flushes and closes the file. Frames from an active replay are recorded even when not connected.

### Replay

Press **Open log...** and select a `.crtd` / `.csv` / `.log` file; the current table is cleared and playback starts immediately at 1×. Speed can be adjusted, and playback paused, stopped, or restarted. Live connection frames can still arrive during replay.

### Sending frames manually

In the right-hand `Send frame` panel fill in ID, Extended, Bus, Data and press **Send** (disabled while disconnected). The result is shown in the bottom status bar.

---

## App Icon and Platform Display

Icon design: a rusty tin can (grey metal body, orange-brown rust patches and speckles on the surface, pull tab on the lid) with a magnifying glass in front (blue rim, gold collar, blue handle). Rust only appears on the can's surface — no rust dripping or spilling off the can; the magnifier's rim is hollow and its lens is translucent, so the can body, rim, and rust behind it show through. The background is fully transparent, leaving only the can and the magnifier.

### Icon files

| Path | Purpose |
| --- | --- |
| `assets/icons/icon.svg` | Vector source (1024×1024 viewBox, transparent background), source of all icons |
| `assets/icons/png/icon_{16,24,32,48,64,128,256,512,1024}x….png` | Transparent PNGs at every size; Linux hicolor, embedded window icon, docs |
| `assets/icons/icon.icns` | macOS application icon (16–1024, incl. @2x) |
| `assets/icons/icon.ico` | Windows multi-resolution icon (16, 24, 32, 48, 64, 128, 256) |

### How each platform shows it

- **All platforms (window / taskbar icon)**: `crates/app/src/main.rs` embeds `icon_256x256.png` with `include_bytes!`, decodes it via `eframe::icon_data::from_png_bytes`, and passes it to `ViewportBuilder::with_icon`. Linux (X11/Wayland) and Windows use this for the window, taskbar, and Alt-Tab icon.
- **macOS (Finder / Dock)**: winit does not support per-window icons on macOS; the Dock icon comes from the `.app` bundle's `Contents/Resources/icon.icns`. Run:
  ```sh
  ./scripts/package-macos.sh          # release build by default; PROFILE=debug for a debug build
  open dist/SavvyCAN-RS.app
  ```
  This creates `dist/SavvyCAN-RS.app` (`Contents/Info.plist` comes from `packaging/macos/Info.plist`, containing `CFBundleIconFile = icon.icns`, ad-hoc signed). After moving it to `/Applications`, both Finder and the Dock show the icon. `dist/` is in `.gitignore`.
- **Linux (desktop menu / Dock)**:
  ```sh
  ./scripts/install-linux.sh          # run on Linux (uses GNU install -D)
  ```
  Installs the binary to `~/.local/bin/savvy-rs`, the 16–512 PNGs to `~/.local/share/icons/hicolor/<N>x<N>/apps/savvy-rs.png`, and `packaging/linux/savvy-rs.desktop` (`Icon=savvy-rs`). Use `PREFIX=/usr/local` to choose a different prefix.
- **Windows (optional .exe icon in File Explorer)**: the runtime taskbar icon is already provided by `with_icon`; to show the icon on the `.exe` in File Explorer too, use [rcedit](https://github.com/electron/rcedit) or embed `icon.ico` as a resource:
  ```bat
  rcedit target\release\savvy-rs.exe --set-icon assets\icons\icon.ico
  ```

### Regenerating the icons

After editing `assets/icons/icon.svg`, run:

```sh
./scripts/make-icons.sh
```

Requires `rsvg-convert` (librsvg), ImageMagick 7 (`magick`, for `.ico`), and macOS `iconutil` (for `.icns`; skipped with a warning on other platforms). The script rewrites all PNGs, `icon.ico`, and `icon.icns`.

---

## Project Structure

```
.
├── Cargo.toml                  # workspace settings and profiles
├── samples/demo.crtd           # sample log (478 frames, ~6 s)
├── assets/icons/               # app icon: icon.svg, png/, icon.icns, icon.ico
├── packaging/                  # platform packaging assets (macOS Info.plist, Linux .desktop)
├── scripts/                    # make-icons.sh, package-macos.sh, install-linux.sh
└── crates/
    ├── can-core/               # GUI-free core library
    │   └── src/
    │       ├── lib.rs
    │       ├── frame.rs        # Frame type (id, extended, bus, timestamp_us, data, len, is_tx)
    │       ├── gvret.rs        # GVRET encoder/decoder, DeviceClock, DeviceMessage
    │       └── log.rs          # CRTD / SavvyCAN CSV / candump read/write and format detection
    └── app/                    # desktop app (binary savvy-rs)
        └── src/
            ├── main.rs         # eframe startup, embedded window icon
            ├── transport.rs    # TCP / Serial background thread, handshake, keepalive, ConnEvent
            └── app.rs          # egui UI, FrameStore, Recorder, Replay
```

### Threading model

- UI thread: eframe's `App::logic` polls events (`poll`) and requests repaints; `App::ui` only draws the interface and handles buttons.
- Connection thread (`transport.rs`): one thread per connection with blocking reads (TCP read timeout 20 ms, serial timeout 20 ms), looping:
  1. Drain `SendFrame` / `Shutdown` commands from the UI
  2. Send keepalive `F1 09` every 250 ms
  3. Read data → `Decoder::push` → send UI events over a `Channel` (`std::sync::mpsc`)
- No async runtime and no extra threads.

---

## GVRET Protocol Implementation Notes

| Item | Implementation |
| --- | --- |
| Handshake (host→device) | `E7 E7 F1 0C F1 06 F1 07 F1 01 F1 09` |
| Keepalive (host→device) | `F1 09` every 250 ms; device replies `F1 09 DE AD` |
| Device→host frame | `F1 00 ts[4]LE id[4]LE(bit31=extended) (bus<<4\|len) data[len] 0x00` |
| Host→device frame | `F1 00 id[4]LE bus len data[len] 0x00` |
| Bus count reply | `F1 0C <n>`; if n > 2, the host sends `F1 0D` for extended bus info (parsed and shown in device info only; frames still show the bus column) |
| Device info | `F1 07` + 8 bytes |
| Bus params | `F1 0B` + 12 bytes × 2 |
| CAN FD config | `F1 0E` + `3 + 5*n` bytes (parsed for capability display only; FD frames are not added to the table) |
| CAN FD frame | `F1 14` is parsed to stay in sync with the stream, but its content is ignored (TWAI is classic CAN only) |

- **Live timestamps**: the device clock is a wrapping 32-bit microsecond counter. `DeviceClock` handles wrap-around and rebases time to "relative to the first frame" (first frame = 0). Replay keeps the original timestamps from the file.
- The decoder tolerates noise bytes in the stream (scans for `F1` and validates lengths), and handles TCP segmentation / coalescing.
- If the device does not answer keepalive for 3 s, the status bar shows a one-time warning but does not disconnect (avoiding false alarms with slow devices).
- A TCP peer close (EOF) is reported immediately as `Disconnected`, avoiding a busy loop.

---

## Log Formats

### CRTD (SavvyCAN native)

```
0.000000 CXX GVRET-PC Reverse Engineering Tool Output V0.1.0
0.000000 1R11 00000123 DE AD BE EF 
0.500000 2T29 18FF50E5 01 02 03 04 05 06 07 08 
```

- The header line's time is the first frame's timestamp.
- Data lines: `seconds (6 decimals) <bus+1><R|T><11|29> <8-hex-digit ID> <hex bytes separated by spaces>` (there is also a trailing space after the last byte).
- When reading, forms without a bus digit such as `R29` and `T11`, and integer microsecond times, are also accepted.

### SavvyCAN native CSV

```
Time Stamp,ID,Extended,Dir,Bus,LEN,D1,D2,D3,D4,D5,D6,D7,D8
0,00000123,false,Rx,0,4,DE,AD,BE,EF,00,00,00,00
500000,18FF50E5,true,Tx,1,8,01,02,03,04,05,06,07,08
```

- Time is an integer number of microseconds (floating-point seconds are tolerated when reading).
- The v1 header without a `Dir` column is also supported when reading.
- Data is always written as 8 bytes, padded with `00`.

### candump

```
(1700000000.123456) can0 123#DEADBEEF
(1700000000.123600) can1 18FF50E5#0102
(1700000000.123700) can0 10F#
can0  100   [2]  11 22
```

- Supports `-L` style, `#R` remote frames (treated as 0 bytes), and the human-readable format.
- Trailing digits of the interface name become the bus (`can1` → 1, `vcan0` → 0).
- Lines without a human-readable timestamp get a synthetic timestamp of "previous line + 1000 µs".
- candump has no direction field, so frames are always read as Rx.

---

## Known Limitations and Future Work

- Focused on **classic CAN (11/29-bit, 0–8 bytes)**; CAN FD frames are currently skipped (sync only) and not displayed.
- Advanced GVRET commands — set bus speed, over-the-wire firmware update, SD logging control, etc. — have no UI yet; the encoders already exist in the core (`encode_get_ext_buses`, `encode_get_fd_settings`, etc.) and can be added as needed.
- No DBC signal decoding, graphing, scripting, or traffic generator yet.
- Bus speed and similar parameters can only be configured on the firmware side; this tool only displays values reported by the device.
- Live timestamps are relative to the first frame, not absolute wall-clock time.
- Table limit is 1 000 000 frames; for longer sessions use recording (written to disk, not limited by memory).
- Serial does not support hardware/software flow control (matching the recommended ESP32RET settings).

### How to extend

- **New log format**: add a `LogFormat` variant, writer, and parser in `crates/can-core/src/log.rs`; update `detect_format` and `save_writer` / `load_reader`.
- **New GVRET command**: add an encoder and `DeviceMessage` variant in `crates/can-core/src/gvret.rs`; map it to a `ConnEvent` in the `run` loop of `crates/app/src/transport.rs`; display it in `ui_side` in `app.rs`.
- **New UI feature**: state lives in `App` (`app.rs`); `FrameStore` is independently testable. Add new side panels in `ui_side` and toolbar rows in `ui_capture_row`.

---

## License and Credits

- Protocol and file-format knowledge comes from the public behavior of SavvyCAN and ESP32RET; this project's code is an independent implementation.
- UI built with [egui / eframe](https://github.com/emilk/egui), serial I/O with [serialport](https://github.com/serialport/serialport-rs), file dialogs with [rfd](https://github.com/PolyMeilex/rfd).
