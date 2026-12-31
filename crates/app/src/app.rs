//! egui front-end: connection panel, virtualized frame table, recorder and
//! real-time log replay.

use std::collections::{HashSet, VecDeque};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use can_core::frame::Frame;
use can_core::gvret::{BusParam, DeviceInfo, FdBusSetting};
use can_core::log::{self, LogFormat};
use egui_extras::{Column, TableBuilder};

use crate::transport::{ConnCommand, ConnEvent, Connection, TransportKind};

/// Maximum number of frames kept in memory for the table (24 bytes each).
const MAX_FRAMES: usize = 1_000_000;

/// Storage key for the persisted theme preference.
const THEME_STORAGE_KEY: &str = "savvy_theme";

/// Theme-dependent accent colours: the dark variants are bright enough to
/// read on a dark background, the light variants are darker for contrast on a
/// light background.
#[derive(Clone, Copy)]
struct Palette {
    green: egui::Color32,
    amber: egui::Color32,
    red: egui::Color32,
    gray: egui::Color32,
}

impl Palette {
    fn for_dark(dark: bool) -> Self {
        if dark {
            Palette {
                green: egui::Color32::from_rgb(0x5C, 0xC0, 0x6A),
                amber: egui::Color32::from_rgb(0xF0, 0xB0, 0x40),
                red: egui::Color32::from_rgb(0xE5, 0x6B, 0x6B),
                gray: egui::Color32::from_rgb(0x9A, 0x9A, 0x9A),
            }
        } else {
            Palette {
                green: egui::Color32::from_rgb(0x1B, 0x7F, 0x3B),
                amber: egui::Color32::from_rgb(0x9A, 0x5B, 0x00),
                red: egui::Color32::from_rgb(0xC0, 0x28, 0x28),
                gray: egui::Color32::from_rgb(0x60, 0x60, 0x60),
            }
        }
    }
}

fn palette(ui: &egui::Ui) -> Palette {
    Palette::for_dark(ui.visuals().dark_mode)
}

/// Window clear colour, which sits behind transparent areas. It must follow
/// the active theme, otherwise the frame table area would stay dark in light
/// mode (eframe's default clear colour ignores the theme).
fn clear_color_for(visuals: &egui::Visuals) -> [f32; 4] {
    visuals.panel_fill.to_normalized_gamma_f32()
}

/// Colour mode selectable from the toolbar. `System` follows the OS theme.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ThemePref {
    System,
    Light,
    Dark,
}

impl ThemePref {
    fn label(self) -> &'static str {
        match self {
            ThemePref::System => "System",
            ThemePref::Light => "Light",
            ThemePref::Dark => "Dark",
        }
    }

    fn key(self) -> &'static str {
        match self {
            ThemePref::System => "system",
            ThemePref::Light => "light",
            ThemePref::Dark => "dark",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        match key {
            "system" => Some(ThemePref::System),
            "light" => Some(ThemePref::Light),
            "dark" => Some(ThemePref::Dark),
            _ => None,
        }
    }

    fn to_egui(self) -> egui::ThemePreference {
        match self {
            ThemePref::System => egui::ThemePreference::System,
            ThemePref::Light => egui::ThemePreference::Light,
            ThemePref::Dark => egui::ThemePreference::Dark,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConnectMode {
    Tcp,
    Serial,
}

enum LinkState {
    Disconnected,
    Connecting(String),
    Connected(String),
}

impl LinkState {
    fn is_busy(&self) -> bool {
        !matches!(self, LinkState::Disconnected)
    }
}

// ---------------------------------------------------------------------------
// Frame store with virtualized-table support and ID filtering
// ---------------------------------------------------------------------------

struct FrameStore {
    frames: VecDeque<Frame>,
    /// Absolute sequence number of `frames.front()`.
    base_seq: u64,
    next_seq: u64,
    dropped: u64,
    filter_text: String,
    filter_active: bool,
    filter_id: Option<u32>,
    /// Absolute sequence numbers of frames matching the filter.
    visible: VecDeque<u64>,
}

impl FrameStore {
    fn new() -> Self {
        FrameStore {
            frames: VecDeque::new(),
            base_seq: 0,
            next_seq: 0,
            dropped: 0,
            filter_text: String::new(),
            filter_active: false,
            filter_id: None,
            visible: VecDeque::new(),
        }
    }

    fn len(&self) -> usize {
        self.frames.len()
    }

    fn visible_count(&self) -> usize {
        if self.filter_active {
            self.visible.len()
        } else {
            self.frames.len()
        }
    }

    fn dropped(&self) -> u64 {
        self.dropped
    }

    fn filter_id(&self) -> Option<u32> {
        self.filter_id
    }

    fn matches(&self, id: u32) -> bool {
        if !self.filter_active {
            true
        } else {
            self.filter_id == Some(id)
        }
    }

    fn push(&mut self, frame: Frame) {
        let seq = self.next_seq;
        self.next_seq += 1;
        if self.filter_active && self.matches(frame.id) {
            self.visible.push_back(seq);
        }
        self.frames.push_back(frame);
        while self.frames.len() > MAX_FRAMES {
            self.frames.pop_front();
            self.base_seq += 1;
            self.dropped += 1;
            if self.filter_active {
                while let Some(&front) = self.visible.front() {
                    if front < self.base_seq {
                        self.visible.pop_front();
                    } else {
                        break;
                    }
                }
            }
        }
    }

    /// Returns `(absolute sequence number, frame)` for a visible table row.
    fn row(&self, visible_index: usize) -> Option<(u64, &Frame)> {
        if self.filter_active {
            let seq = *self.visible.get(visible_index)?;
            let idx = seq.checked_sub(self.base_seq)? as usize;
            Some((seq, self.frames.get(idx)?))
        } else {
            let frame = self.frames.get(visible_index)?;
            Some((self.base_seq + visible_index as u64, frame))
        }
    }

    fn set_filter(&mut self, text: &str) {
        self.filter_text = text.to_string();
        self.filter_active = !text.trim().is_empty();
        self.filter_id = parse_id_filter(text);
        self.visible.clear();
        if self.filter_active {
            for (i, frame) in self.frames.iter().enumerate() {
                if self.filter_id == Some(frame.id) {
                    self.visible.push_back(self.base_seq + i as u64);
                }
            }
        }
    }

    fn clear(&mut self) {
        self.frames.clear();
        self.visible.clear();
        self.base_seq = 0;
        self.next_seq = 0;
        self.dropped = 0;
    }
}

fn parse_id_filter(text: &str) -> Option<u32> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    parse_hex_id(t).ok()
}

/// Parse a CAN ID in hex ("123", "0x123", "18FF50E5", "18FF50E5x").
fn parse_hex_id(s: &str) -> Result<u32, String> {
    let mut t = s.trim();
    t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
    t = t.strip_suffix('x').or_else(|| t.strip_suffix('X')).unwrap_or(t);
    if t.is_empty() {
        return Err("ID is empty".into());
    }
    let v = u32::from_str_radix(t, 16).map_err(|_| format!("invalid hex ID '{s}'"))?;
    if v > 0x1FFF_FFFF {
        return Err(format!("ID '{s}' does not fit in 29 bits"));
    }
    Ok(v)
}

/// Parse data bytes from hex text: "DE AD BE EF", "DE,AD,BE,EF", "0xDE 0xAD"
/// or a contiguous "DEADBEEF".
fn parse_hex_bytes(s: &str) -> Result<Vec<u8>, String> {
    let normalized: String = s
        .chars()
        .map(|c| if c == ',' || c == ':' || c == '-' || c.is_whitespace() { ' ' } else { c })
        .collect();
    let toks: Vec<&str> = normalized.split_whitespace().collect();
    let mut out = Vec::new();
    for tok in toks {
        let t = tok.strip_prefix("0x").or_else(|| tok.strip_prefix("0X")).unwrap_or(tok);
        if t.is_empty() {
            continue;
        }
        if t.len() % 2 != 0 {
            return Err(format!("hex data '{tok}' has an odd number of digits"));
        }
        for pair in t.as_bytes().chunks(2) {
            let part = std::str::from_utf8(pair).unwrap();
            let b = u8::from_str_radix(part, 16)
                .map_err(|_| format!("invalid hex byte '{part}' in data"))?;
            out.push(b);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Recorder (streaming to CRTD / native CSV / candump)
// ---------------------------------------------------------------------------

struct Recorder {
    writer: BufWriter<File>,
    format: LogFormat,
    path: String,
    frames_written: u64,
    header_written: bool,
    first_ts_us: Option<i64>,
    last_flush: Instant,
    started: Instant,
}

impl Recorder {
    fn create(path: &Path, format: LogFormat) -> Result<Self, String> {
        let file = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
        let mut writer = BufWriter::with_capacity(256 * 1024, file);
        let mut header_written = false;
        if format == LogFormat::NativeCsv {
            writeln!(writer, "{}", log::NATIVE_CSV_HEADER)
                .map_err(|e| format!("write header: {e}"))?;
            header_written = true;
        }
        Ok(Recorder {
            writer,
            format,
            path: path.display().to_string(),
            frames_written: 0,
            header_written,
            first_ts_us: None,
            last_flush: Instant::now(),
            started: Instant::now(),
        })
    }

    fn write(&mut self, frame: &Frame) -> Result<(), String> {
        let first_ts = *self.first_ts_us.get_or_insert(frame.timestamp_us);
        if self.format == LogFormat::Crtd && !self.header_written {
            log::write_crtd_header(&mut self.writer, first_ts).map_err(|e| e.to_string())?;
            self.header_written = true;
        }
        let res = match self.format {
            LogFormat::Crtd => log::write_crtd_frame(&mut self.writer, frame),
            LogFormat::NativeCsv => log::write_native_csv_frame(&mut self.writer, frame),
            LogFormat::Candump => log::write_candump_frame(&mut self.writer, frame),
        };
        res.map_err(|e| format!("write frame: {e}"))?;
        self.frames_written += 1;
        Ok(())
    }

    fn flush(&mut self) -> Result<(), String> {
        self.writer.flush().map_err(|e| format!("flush: {e}"))
    }

    fn finish(mut self) -> Result<u64, String> {
        if self.format == LogFormat::Crtd && !self.header_written {
            // Keep the file valid even when no frame was recorded.
            log::write_crtd_header(&mut self.writer, 0).map_err(|e| e.to_string())?;
        }
        self.flush()?;
        Ok(self.frames_written)
    }
}

// ---------------------------------------------------------------------------
// Replay (real-time playback of a loaded log at a selectable speed)
// ---------------------------------------------------------------------------

struct Replay {
    path: String,
    format: LogFormat,
    frames: Vec<Frame>,
    pos: usize,
    playing: bool,
    finished: bool,
    speed: f32,
    file_time_us: f64,
    last_tick: Instant,
}

impl Replay {
    fn load(path: &Path) -> Result<Self, String> {
        let (format, frames) = log::load_file(path)?;
        if frames.is_empty() {
            return Err("file contains no frames".into());
        }
        Ok(Replay {
            path: path.display().to_string(),
            format,
            frames,
            pos: 0,
            playing: false,
            finished: false,
            speed: 1.0,
            file_time_us: 0.0,
            last_tick: Instant::now(),
        })
    }

    fn start(&mut self) {
        if self.finished || self.pos >= self.frames.len() {
            self.pos = 0;
            self.finished = false;
        }
        if self.pos == 0 {
            // Slightly before the first frame so it is emitted on the first tick.
            self.file_time_us = self.frames[0].timestamp_us as f64 - 1.0;
        }
        self.last_tick = Instant::now();
        self.playing = true;
    }

    fn pause(&mut self) {
        self.playing = false;
    }

    fn stop(&mut self) {
        self.playing = false;
        self.finished = false;
        self.pos = 0;
        self.file_time_us = 0.0;
    }

    /// Advance the replay clock and return the frames that are now due.
    fn tick(&mut self) -> Vec<Frame> {
        let mut due = Vec::new();
        if !self.playing {
            return due;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f64() * 1_000_000.0 * self.speed as f64;
        self.last_tick = now;
        self.file_time_us += dt;
        while self.pos < self.frames.len()
            && (self.frames[self.pos].timestamp_us as f64) <= self.file_time_us
        {
            due.push(self.frames[self.pos]);
            self.pos += 1;
        }
        if self.pos >= self.frames.len() {
            self.playing = false;
            self.finished = true;
        }
        due
    }
}

// ---------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------

pub struct App {
    // Appearance
    theme: ThemePref,

    // Link configuration / state
    mode: ConnectMode,
    tcp_host: String,
    tcp_port: String,
    serial_ports: Vec<String>,
    serial_port: Option<String>,
    serial_baud: String,
    conn: Option<Connection>,
    link: LinkState,
    device_info: Option<DeviceInfo>,
    num_buses: Option<u8>,
    bus_params: Option<[BusParam; 2]>,
    fd_settings: Option<Vec<FdBusSetting>>,
    last_device_us: Option<u32>,

    // Frames
    store: FrameStore,
    filter_text: String,
    paused: bool,
    follow_tail: bool,
    total_frames: u64,
    dropped_paused: u64,
    unique_ids: HashSet<u32>,
    fps: f32,
    rate_count: u32,
    rate_window_start: Instant,

    // Recording
    record_format: LogFormat,
    recorder: Option<Recorder>,

    // Replay
    replay: Option<Replay>,

    // Send frame panel
    send_id: String,
    send_ext: bool,
    send_bus: u8,
    send_data: String,

    // Misc
    last_dir: Option<PathBuf>,
    last_message: String,
    is_error: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // Restore the last chosen theme (default: dark, the original look).
        let theme = cc
            .storage
            .and_then(|s| s.get_string(THEME_STORAGE_KEY))
            .and_then(|k| ThemePref::from_key(&k))
            .unwrap_or(ThemePref::Dark);
        cc.egui_ctx.set_theme(theme.to_egui());
        let mut app = App {
            theme,
            mode: ConnectMode::Tcp,
            tcp_host: "192.168.4.1".into(),
            tcp_port: "23".into(),
            serial_ports: Vec::new(),
            serial_port: None,
            serial_baud: "1000000".into(),
            conn: None,
            link: LinkState::Disconnected,
            device_info: None,
            num_buses: None,
            bus_params: None,
            fd_settings: None,
            last_device_us: None,
            store: FrameStore::new(),
            filter_text: String::new(),
            paused: false,
            follow_tail: true,
            total_frames: 0,
            dropped_paused: 0,
            unique_ids: HashSet::new(),
            fps: 0.0,
            rate_count: 0,
            rate_window_start: Instant::now(),
            record_format: LogFormat::Crtd,
            recorder: None,
            replay: None,
            send_id: String::new(),
            send_ext: false,
            send_bus: 0,
            send_data: String::new(),
            last_dir: None,
            last_message: String::new(),
            is_error: false,
        };
        app.refresh_serial_ports();
        app
    }

    fn set_info(&mut self, msg: impl Into<String>) {
        self.last_message = msg.into();
        self.is_error = false;
    }

    fn set_error(&mut self, msg: impl Into<String>) {
        self.last_message = msg.into();
        self.is_error = true;
    }

    fn refresh_serial_ports(&mut self) {
        match serialport::available_ports() {
            Ok(ports) => {
                self.serial_ports = ports.into_iter().map(|p| p.port_name).collect();
                self.serial_ports.sort();
                // On macOS only the "cu.*" call-out devices should be used for
                // connections; keep tty.* out when a cu.* twin exists.
                let cu_only: Vec<String> = self
                    .serial_ports
                    .iter()
                    .filter(|p| !p.contains("/dev/tty.") || !self.serial_ports.iter().any(|q| q.contains("/dev/cu.") && q.ends_with(&p[9..])))
                    .cloned()
                    .collect();
                if !cu_only.is_empty() {
                    self.serial_ports = cu_only;
                }
                let still_there = self
                    .serial_port
                    .as_ref()
                    .map(|p| self.serial_ports.contains(p))
                    .unwrap_or(false);
                if !still_there {
                    self.serial_port = self.serial_ports.first().cloned();
                }
            }
            Err(e) => {
                self.serial_ports.clear();
                self.serial_port = None;
                self.set_error(format!("List serial ports failed: {e}"));
            }
        }
    }

    fn connect(&mut self) {
        if self.conn.is_some() {
            return;
        }
        let kind = match self.mode {
            ConnectMode::Tcp => {
                let host = self.tcp_host.trim().to_string();
                if host.is_empty() {
                    self.set_error("Host / IP is empty");
                    return;
                }
                let port: u16 = match self.tcp_port.trim().parse() {
                    Ok(p) if p > 0 => p,
                    _ => {
                        self.set_error("Invalid TCP port");
                        return;
                    }
                };
                TransportKind::Tcp { host, port }
            }
            ConnectMode::Serial => {
                let Some(port) = self.serial_port.clone() else {
                    self.set_error("No serial port selected - plug in the board and click Refresh");
                    return;
                };
                let baud: u32 = match self.serial_baud.trim().parse() {
                    Ok(b) if b >= 9600 => b,
                    _ => {
                        self.set_error("Invalid baud rate");
                        return;
                    }
                };
                TransportKind::Serial { port, baud }
            }
        };
        self.device_info = None;
        self.num_buses = None;
        self.bus_params = None;
        self.fd_settings = None;
        self.last_device_us = None;
        let desc = kind.description();
        self.link = LinkState::Connecting(desc.clone());
        self.set_info(format!("Connecting to {desc}..."));
        self.conn = Some(Connection::spawn(kind));
    }

    fn disconnect(&mut self) {
        self.conn = None; // Drop sends Shutdown to the worker thread.
        self.link = LinkState::Disconnected;
        self.set_info("Disconnected");
    }

    fn clear_frames(&mut self) {
        self.store.clear();
        self.unique_ids.clear();
        self.total_frames = 0;
        self.dropped_paused = 0;
        self.fps = 0.0;
        self.rate_count = 0;
        self.rate_window_start = Instant::now();
    }

    /// Add one frame to the table and the active recorder.
    ///
    /// `from_replay` frames are always shown; live frames are skipped for the
    /// table while "Pause capture" is on, but still written to the recording.
    fn ingest(&mut self, frame: Frame, from_replay: bool) {
        self.rate_count += 1;

        let mut rec_error = None;
        if let Some(rec) = self.recorder.as_mut() {
            if let Err(e) = rec.write(&frame) {
                rec_error = Some(e);
            }
        }
        if let Some(e) = rec_error {
            self.recorder = None;
            self.set_error(format!("Recording stopped: {e}"));
        }

        if self.paused && !from_replay {
            self.dropped_paused += 1;
            return;
        }
        self.total_frames += 1;
        self.unique_ids.insert(frame.id);
        self.store.push(frame);
    }

    fn drain_connection_events(&mut self) {
        let mut events: Vec<ConnEvent> = Vec::new();
        let mut channel_closed = false;
        if let Some(conn) = &self.conn {
            loop {
                match conn.evt_rx.try_recv() {
                    Ok(ev) => events.push(ev),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        channel_closed = true;
                        break;
                    }
                }
            }
        }
        if events.is_empty() && !channel_closed {
            return;
        }

        let mut saw_disconnect = false;
        for ev in events {
            match ev {
                ConnEvent::Connected(desc) => {
                    self.link = LinkState::Connected(desc.clone());
                    self.set_info(format!("Connected to {desc}"));
                }
                ConnEvent::Disconnected(reason) => {
                    saw_disconnect = true;
                    self.set_error(format!("Disconnected: {reason}"));
                }
                ConnEvent::Status(msg) => self.set_info(msg),
                ConnEvent::Frame(frame) => self.ingest(frame, false),
                ConnEvent::DeviceInfo(info) => self.device_info = Some(info),
                ConnEvent::BusParams(params) => self.bus_params = Some(params),
                ConnEvent::NumBuses(n) => self.num_buses = Some(n),
                ConnEvent::TimeSync { device_us } => self.last_device_us = Some(device_us),
                ConnEvent::FdSettings(settings) => self.fd_settings = Some(settings),
            }
        }

        if saw_disconnect {
            self.link = LinkState::Disconnected;
            self.conn = None;
        } else if channel_closed && self.conn.is_some() {
            // Worker ended without a Disconnected event (e.g. shutdown race).
            self.link = LinkState::Disconnected;
            self.conn = None;
            if !self.is_error {
                self.set_info("Connection closed");
            }
        }
    }

    fn send_frame(&mut self) {
        let id = match parse_hex_id(&self.send_id) {
            Ok(v) => v,
            Err(e) => {
                self.set_error(format!("Send: {e}"));
                return;
            }
        };
        let extended = self.send_ext || id > 0x7FF;
        let data = match parse_hex_bytes(&self.send_data) {
            Ok(d) => d,
            Err(e) => {
                self.set_error(format!("Send: {e}"));
                return;
            }
        };
        if data.len() > 8 {
            self.set_error(format!(
                "Send: {} data bytes given, classic CAN allows at most 8",
                data.len()
            ));
            return;
        }
        let frame = Frame::new(id, extended, self.send_bus, 0, &data, true);
        let id_text = if extended {
            format!("{:08X}", id)
        } else {
            format!("{:03X}", id)
        };
        let data_text = frame.data_hex();
        match &self.conn {
            Some(conn) => match conn.cmd_tx.send(ConnCommand::SendFrame(frame)) {
                Ok(()) => self.set_info(format!(
                    "Sent {id_text} (bus {}, {} bytes) {data_text}",
                    frame.bus, frame.len
                )),
                Err(e) => self.set_error(format!("Send failed: {e}")),
            },
            None => self.set_error("Send failed: not connected"),
        }
    }

    fn start_recording(&mut self) {
        let fmt = self.record_format;
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let file_name = format!("capture_{}.{}", epoch, fmt.extension());
        let mut dialog = rfd::FileDialog::new()
            .add_filter(fmt.label(), &[fmt.extension()])
            .set_file_name(&file_name);
        if let Some(dir) = &self.last_dir {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else {
            return;
        };
        let path = if path.extension().is_none() {
            path.with_extension(fmt.extension())
        } else {
            path
        };
        if let Some(parent) = path.parent() {
            self.last_dir = Some(parent.to_path_buf());
        }
        match Recorder::create(&path, fmt) {
            Ok(rec) => {
                self.set_info(format!("Recording to {} ({})", path.display(), fmt.label()));
                self.recorder = Some(rec);
            }
            Err(e) => self.set_error(format!("Cannot start recording: {e}")),
        }
    }

    fn stop_recording(&mut self) {
        if let Some(rec) = self.recorder.take() {
            let path = rec.path.clone();
            match rec.finish() {
                Ok(n) => self.set_info(format!("Recorded {n} frames to {path}")),
                Err(e) => self.set_error(format!("Finishing recording failed: {e}")),
            }
        }
    }

    fn open_log(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .add_filter("CAN logs (crtd, csv, log)", &["crtd", "crt", "csv", "log"])
            .add_filter("All files", &["*"]);
        if let Some(dir) = &self.last_dir {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.pick_file() else {
            return;
        };
        if let Some(parent) = path.parent() {
            self.last_dir = Some(parent.to_path_buf());
        }
        match Replay::load(&path) {
            Ok(mut replay) => {
                self.clear_frames();
                replay.start();
                let msg = format!(
                    "Replay: {} frames from {} ({})",
                    replay.frames.len(),
                    path.display(),
                    replay.format.label()
                );
                self.replay = Some(replay);
                self.set_info(msg);
            }
            Err(e) => self.set_error(format!("Open log failed: {e}")),
        }
    }

    // -- per-frame work (no UI) ------------------------------------------------

    fn poll(&mut self) {
        self.drain_connection_events();

        let due: Vec<Frame> = match self.replay.as_mut() {
            Some(r) => r.tick(),
            None => Vec::new(),
        };
        for frame in due {
            self.ingest(frame, true);
        }

        let mut flush_err = None;
        if let Some(rec) = &mut self.recorder {
            if rec.last_flush.elapsed() >= Duration::from_millis(500) {
                match rec.flush() {
                    Ok(()) => rec.last_flush = Instant::now(),
                    Err(e) => flush_err = Some(e),
                }
            }
        }
        if let Some(e) = flush_err {
            self.recorder = None;
            self.set_error(format!("Recording stopped: {e}"));
        }

        let now = Instant::now();
        let elapsed = now.duration_since(self.rate_window_start).as_secs_f64();
        if elapsed >= 1.0 {
            self.fps = if self.rate_count > 0 {
                self.rate_count as f32 / elapsed as f32
            } else {
                0.0
            };
            self.rate_count = 0;
            self.rate_window_start = now;
        }
    }

    // -- UI sections -------------------------------------------------------------

    /// Theme picker; switching takes effect immediately and is persisted in
    /// `App::save` when the app exits.
    fn ui_theme_selector(&mut self, ui: &mut egui::Ui) {
        let previous = self.theme;
        egui::ComboBox::from_id_salt("theme_mode")
            .width(78.0)
            .selected_text(self.theme.label())
            .show_ui(ui, |ui| {
                for t in [ThemePref::System, ThemePref::Light, ThemePref::Dark] {
                    ui.selectable_value(&mut self.theme, t, t.label());
                }
            });
        if self.theme != previous {
            ui.ctx().set_theme(self.theme.to_egui());
            ui.ctx().request_repaint();
        }
    }

    fn ui_connection(&mut self, ui: &mut egui::Ui) {
        let pal = palette(ui);
        ui.horizontal_wrapped(|ui| {
            ui.strong("GVRET link:");
            let busy = self.link.is_busy();
            ui.add_enabled_ui(!busy, |ui| {
                egui::ComboBox::from_id_salt("conn_mode")
                    .width(120.0)
                    .selected_text(match self.mode {
                        ConnectMode::Tcp => "TCP / WiFi",
                        ConnectMode::Serial => "Serial / USB",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.mode, ConnectMode::Tcp, "TCP / WiFi");
                        ui.selectable_value(&mut self.mode, ConnectMode::Serial, "Serial / USB");
                    });
                match self.mode {
                    ConnectMode::Tcp => {
                        ui.label("Host:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.tcp_host)
                                .desired_width(120.0)
                                .hint_text("192.168.4.1"),
                        );
                        ui.label("Port:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.tcp_port).desired_width(44.0),
                        );
                    }
                    ConnectMode::Serial => {
                        if ui.button("Refresh").clicked() {
                            self.refresh_serial_ports();
                        }
                        let selected = self
                            .serial_port
                            .clone()
                            .unwrap_or_else(|| "(no serial port found)".to_string());
                        egui::ComboBox::from_id_salt("serial_port")
                            .width(210.0)
                            .selected_text(selected)
                            .show_ui(ui, |ui| {
                                for p in &self.serial_ports {
                                    ui.selectable_value(&mut self.serial_port, Some(p.clone()), p);
                                }
                            });
                        ui.label("Baud:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.serial_baud).desired_width(76.0),
                        );
                    }
                }
            });
            if !busy {
                if ui.button("Connect").clicked() {
                    self.connect();
                }
            } else if ui.button("Disconnect").clicked() {
                self.disconnect();
            }
            let (color, text) = match &self.link {
                LinkState::Disconnected => (pal.gray, "Disconnected".to_string()),
                LinkState::Connecting(d) => (pal.amber, format!("Connecting to {d}...")),
                LinkState::Connected(d) => (pal.green, format!("Connected: {d}")),
            };
            ui.colored_label(color, text);

            // Right-align the colour-mode picker at the end of the row.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.ui_theme_selector(ui);
                ui.label("Theme:");
            });
        });
    }

    fn ui_capture_row(&mut self, ui: &mut egui::Ui) {
        let pal = palette(ui);
        ui.horizontal_wrapped(|ui| {
            // --- recording ---
            ui.strong("Record:");
            ui.add_enabled_ui(self.recorder.is_none(), |ui| {
                egui::ComboBox::from_id_salt("record_format")
                    .width(130.0)
                    .selected_text(self.record_format.label())
                    .show_ui(ui, |ui| {
                        for fmt in [LogFormat::Crtd, LogFormat::NativeCsv, LogFormat::Candump] {
                            ui.selectable_value(&mut self.record_format, fmt, fmt.label());
                        }
                    });
            });
            if self.recorder.is_none() {
                if ui.button("Record").clicked() {
                    self.start_recording();
                }
            } else if ui.button("Stop recording").clicked() {
                self.stop_recording();
            }

            ui.separator();

            // --- replay ---
            ui.strong("Replay:");
            if ui.button("Open log...").clicked() {
                self.open_log();
            }
            if let Some(replay) = &mut self.replay {
                let name = Path::new(&replay.path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("(log)")
                    .to_string();
                ui.label(format!(
                    "{} ({}/{})",
                    shorten(&name, 26),
                    replay.pos,
                    replay.frames.len()
                ));
                egui::ComboBox::from_id_salt("replay_speed")
                    .width(64.0)
                    .selected_text(format!("{}x", replay.speed))
                    .show_ui(ui, |ui| {
                        for s in [0.25f32, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 64.0] {
                            ui.selectable_value(&mut replay.speed, s, format!("{s}x"));
                        }
                    });
                if replay.playing {
                    if ui.button("Pause").clicked() {
                        replay.pause();
                    }
                } else if replay.finished {
                    if ui.button("Replay again").clicked() {
                        replay.start();
                    }
                } else if ui.button("Play").clicked() {
                    replay.start();
                }
                if ui.button("Stop").clicked() {
                    replay.stop();
                }
            }

            ui.separator();

            if ui.button("Clear").clicked() {
                self.clear_frames();
            }
            ui.checkbox(&mut self.paused, "Pause capture").on_hover_text(
                "Live frames are not added to the table while paused.\nRecording (if active) continues.",
            );
            ui.checkbox(&mut self.follow_tail, "Follow tail")
                .on_hover_text("Keep the table scrolled to the newest frame.");

            ui.label("Filter ID:");
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.filter_text)
                    .desired_width(96.0)
                    .hint_text("hex, e.g. 1A0"),
            );
            if resp.changed() {
                let text = self.filter_text.clone();
                self.store.set_filter(&text);
            }
            if !self.filter_text.trim().is_empty() && self.store.filter_id().is_none() {
                ui.colored_label(pal.red, "invalid hex ID");
            }
        });
    }

    fn ui_side(&mut self, ui: &mut egui::Ui) {
        let pal = palette(ui);
        ui.add_space(4.0);
        ui.heading("Send frame");
        ui.add_space(2.0);

        egui::Grid::new("send_grid")
            .num_columns(2)
            .spacing([8.0, 4.0])
            .show(ui, |ui| {
                ui.label("ID (hex)");
                ui.add(
                    egui::TextEdit::singleline(&mut self.send_id)
                        .desired_width(f32::INFINITY)
                        .hint_text("123 / 18FF50E5"),
                );
                ui.end_row();
                ui.label("Extended");
                ui.checkbox(&mut self.send_ext, "29-bit ID");
                ui.end_row();
                ui.label("Bus");
                egui::ComboBox::from_id_salt("send_bus")
                    .selected_text(self.send_bus.to_string())
                    .show_ui(ui, |ui| {
                        for b in 0..=3u8 {
                            ui.selectable_value(&mut self.send_bus, b, b.to_string());
                        }
                    });
                ui.end_row();
                ui.label("Data (hex)");
                ui.add(
                    egui::TextEdit::singleline(&mut self.send_data)
                        .desired_width(f32::INFINITY)
                        .hint_text("DE AD BE EF"),
                );
                ui.end_row();
            });

        ui.add_space(4.0);
        let connected = matches!(self.link, LinkState::Connected(_));
        if ui
            .add_enabled(connected, egui::Button::new("Send"))
            .on_disabled_hover_text("Connect to a GVRET device first")
            .clicked()
        {
            self.send_frame();
        }

        ui.add_space(6.0);
        ui.separator();

        // --- device info ---
        ui.heading("Device");
        if let Some(info) = self.device_info {
            ui.label(format!("GVRET build: 0x{:04X} ({})", info.build, info.build));
            ui.small(format!(
                "EEPROM 0x{:02X}, file type {}, auto-log {}, single-wire {}",
                info.eeprom, info.file_type, info.auto_log, info.single_wire
            ));
        } else if connected {
            ui.small("Waiting for device info...");
        } else {
            ui.small("Not connected.");
        }
        if let Some(n) = self.num_buses {
            ui.small(format!("Buses reported by device: {n}"));
        }
        if let Some(params) = self.bus_params {
            for (i, p) in params.iter().enumerate() {
                let state = if p.enabled {
                    format!("{} bps", p.speed)
                } else {
                    "disabled".to_string()
                };
                let listen = if p.listen_only { " (listen-only)" } else { "" };
                ui.small(format!("Bus {i}: {state}{listen}"));
            }
        }
        if let Some(fd) = &self.fd_settings {
            let capable = fd.iter().filter(|f| f.capable).count();
            if capable > 0 {
                let enabled = fd.iter().filter(|f| f.enabled).count();
                ui.small(format!("CAN FD: {capable} capable bus(es), {enabled} enabled"));
            }
        }
        if let Some(us) = self.last_device_us {
            ui.small(format!(
                "Device clock at handshake: {:.3} s",
                us as f64 / 1_000_000.0
            ));
        }

        ui.add_space(6.0);
        ui.separator();

        // --- statistics ---
        ui.heading("Statistics");
        egui::Grid::new("stats_grid")
            .num_columns(2)
            .spacing([12.0, 2.0])
            .show(ui, |ui| {
                ui.label("Frames / s");
                ui.label(format!("{:.0}", self.fps));
                ui.end_row();
                ui.label("Buffered");
                ui.label(format!("{}", self.store.len()));
                ui.end_row();
                ui.label("Visible rows");
                ui.label(format!("{}", self.store.visible_count()));
                ui.end_row();
                ui.label("Captured");
                ui.label(format!("{}", self.total_frames));
                ui.end_row();
                ui.label("Unique IDs");
                ui.label(format!("{}", self.unique_ids.len()));
                ui.end_row();
                ui.label("Buffer dropped");
                ui.label(format!("{}", self.store.dropped()));
                ui.end_row();
                ui.label("Paused dropped");
                ui.label(format!("{}", self.dropped_paused));
                ui.end_row();
            });

        if let Some(rec) = &self.recorder {
            ui.add_space(6.0);
            ui.label(egui::RichText::new(format!("REC ({})", rec.format.label())).color(pal.red));
            ui.small(shorten(&rec.path, 34));
            ui.small(format!(
                "{} frames, {:.1} s",
                rec.frames_written,
                rec.started.elapsed().as_secs_f64()
            ));
        }
        if let Some(replay) = &self.replay {
            ui.add_space(6.0);
            ui.label(egui::RichText::new("REPLAY").color(pal.amber));
            ui.small(shorten(&replay.path, 34));
            let state = if replay.playing {
                "playing"
            } else if replay.finished {
                "finished"
            } else {
                "paused"
            };
            ui.small(format!(
                "{}/{} frames, {}x, {state}",
                replay.pos,
                replay.frames.len(),
                replay.speed
            ));
        }
    }

    fn ui_table(&mut self, ui: &mut egui::Ui) {
        let row_count = self.store.visible_count();
        if row_count == 0 {
            ui.centered_and_justified(|ui| {
                let msg = if self.store.len() == 0 {
                    "No frames yet.\nConnect to a GVRET device (TCP/WiFi or Serial/USB) or open a log to replay."
                } else {
                    "No frames match the ID filter."
                };
                ui.label(msg);
            });
            return;
        }

        let store = &self.store;
        let mut table = TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(68.0))
            .column(Column::exact(104.0))
            .column(Column::exact(92.0))
            .column(Column::exact(44.0))
            .column(Column::exact(38.0))
            .column(Column::exact(40.0))
            .column(Column::exact(40.0))
            .column(Column::remainder())
            .min_scrolled_height(0.0);
        if self.follow_tail {
            table = table.scroll_to_row(row_count - 1, Some(egui::Align::BOTTOM));
        }

        table
            .header(20.0, |mut header| {
                for title in [
                    "#", "Time (s)", "ID", "Type", "Bus", "Dir", "DLC", "Data",
                ] {
                    header.col(|ui| {
                        ui.strong(title);
                    });
                }
            })
            .body(|body| {
                body.rows(18.0, row_count, |mut row| {
                    let idx = row.index();
                    if let Some((seq, f)) = store.row(idx) {
                        row.col(|ui| {
                            ui.monospace(format!("{}", seq + 1));
                        });
                        row.col(|ui| {
                            ui.monospace(format!("{:.6}", f.timestamp_us as f64 / 1_000_000.0));
                        });
                        row.col(|ui| {
                            if f.extended {
                                ui.monospace(format!("{:08X}", f.id));
                            } else {
                                ui.monospace(format!("{:03X}", f.id));
                            }
                        });
                        row.col(|ui| {
                            ui.monospace(if f.extended { "29" } else { "11" });
                        });
                        row.col(|ui| {
                            ui.monospace(format!("{}", f.bus));
                        });
                        row.col(|ui| {
                            ui.monospace(if f.is_tx { "Tx" } else { "Rx" });
                        });
                        row.col(|ui| {
                            ui.monospace(format!("{}", f.len));
                        });
                        row.col(|ui| {
                            ui.monospace(f.data_hex());
                        });
                    }
                });
            });
    }
}

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string(THEME_STORAGE_KEY, self.theme.key().to_string());
    }

    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        clear_color_for(visuals)
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();

        let replay_playing = self.replay.as_ref().map(|r| r.playing).unwrap_or(false);
        if replay_playing {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if self.link.is_busy() || self.recorder.is_some() {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("top_panel").show(ui, |ui| {
            ui.add_space(4.0);
            self.ui_connection(ui);
            ui.add_space(2.0);
            self.ui_capture_row(ui);
            ui.add_space(4.0);
        });

        egui::Panel::bottom("status_panel").show(ui, |ui| {
            ui.add_space(2.0);
            let color = if self.is_error {
                palette(ui).red
            } else {
                ui.visuals().weak_text_color()
            };
            let text = if self.last_message.is_empty() {
                "Ready."
            } else {
                self.last_message.as_str()
            };
            ui.colored_label(color, text);
            ui.add_space(2.0);
        });

        egui::Panel::right("side_panel")
            .resizable(true)
            .default_size(250.0)
            .show(ui, |ui| {
                self.ui_side(ui);
            });

        // Paint the table area with the themed panel fill (instead of leaving
        // it transparent) so its background, stripes and text all switch
        // together with the colour mode.
        let table_frame = egui::Frame::central_panel(ui.style()).inner_margin(egui::Margin::ZERO);
        egui::CentralPanel::default()
            .frame(table_frame)
            .show(ui, |ui| {
                self.ui_table(ui);
            });
    }
}

fn shorten(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let keep = max_chars.saturating_sub(3);
        let head: String = s.chars().take(keep / 2).collect();
        let tail: String = s.chars().rev().take(keep - keep / 2).collect::<String>().chars().rev().collect();
        format!("{head}...{tail}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn parses_ids() {
        assert_eq!(parse_hex_id("123").unwrap(), 0x123);
        assert_eq!(parse_hex_id("0x18FF50E5").unwrap(), 0x18FF_50E5);
        assert_eq!(parse_hex_id("18FF50E5x").unwrap(), 0x18FF_50E5);
        assert!(parse_hex_id("").is_err());
        assert!(parse_hex_id("xyz").is_err());
        assert!(parse_hex_id("FFFFFFFF").is_err());
    }

    #[test]
    fn parses_data_bytes() {
        assert_eq!(parse_hex_bytes("DE AD BE EF").unwrap(), vec![0xDE, 0xAD, 0xBE, 0xEF]);
        assert_eq!(parse_hex_bytes("deadbeef").unwrap(), vec![0xDE, 0xAD, 0xBE, 0xEF]);
        assert_eq!(parse_hex_bytes("0xDE,0xAD").unwrap(), vec![0xDE, 0xAD]);
        assert_eq!(parse_hex_bytes("").unwrap(), Vec::<u8>::new());
        assert!(parse_hex_bytes("ABC").is_err());
        assert!(parse_hex_bytes("ZZ").is_err());
    }

    #[test]
    fn store_filters_and_tracks_sequences() {
        let mut store = FrameStore::new();
        for (i, id) in [0x100u32, 0x200, 0x100, 0x300, 0x100].into_iter().enumerate() {
            store.push(Frame::new(id, false, 0, i as i64, &[i as u8], false));
        }
        assert_eq!(store.len(), 5);
        assert_eq!(store.visible_count(), 5);
        assert_eq!(store.row(0).unwrap().0, 0);
        assert_eq!(store.row(4).unwrap().1.id, 0x100);

        store.set_filter("100");
        assert_eq!(store.visible_count(), 3);
        assert_eq!(store.row(0).unwrap().0, 0);
        assert_eq!(store.row(1).unwrap().0, 2);
        assert_eq!(store.row(2).unwrap().0, 4);
        assert_eq!(store.row(2).unwrap().1.id, 0x100);

        store.set_filter("nothex");
        assert_eq!(store.visible_count(), 0);
        assert_eq!(store.filter_id(), None);

        store.set_filter("");
        assert_eq!(store.visible_count(), 5);
    }

    #[test]
    fn recorder_roundtrip_crtd_and_csv() {
        let frames = vec![
            Frame::new(0x123, false, 0, 0, &[0xDE, 0xAD], false),
            Frame::new(0x18FF_50E5, true, 1, 500_000, &[1, 2, 3, 4, 5, 6, 7, 8], true),
        ];
        for fmt in [LogFormat::Crtd, LogFormat::NativeCsv] {
            let path = std::env::temp_dir().join(format!(
                "savvy_rs_recorder_test_{}_{}.{}",
                std::process::id(),
                if fmt == LogFormat::Crtd { "crtd" } else { "csv" },
                fmt.extension()
            ));
            let mut rec = Recorder::create(&path, fmt).unwrap();
            for f in &frames {
                rec.write(f).unwrap();
            }
            assert_eq!(rec.finish().unwrap(), 2);
            let (detected, loaded) = log::load_file(&path).unwrap();
            assert_eq!(detected, fmt);
            assert_eq!(loaded, frames);
            let _ = std::fs::remove_file(&path);
        }
    }

    #[test]
    fn replay_emits_and_finishes() {
        let frames = vec![
            Frame::new(0x1, false, 0, 1_000, &[1], false),
            Frame::new(0x2, false, 0, 1_000_000, &[2], false), // 1 s later
        ];
        let mut replay = Replay {
            path: "mem".into(),
            format: LogFormat::Crtd,
            frames,
            pos: 0,
            playing: false,
            finished: false,
            speed: 1.0,
            file_time_us: 0.0,
            last_tick: Instant::now(),
        };
        replay.start();
        std::thread::sleep(Duration::from_millis(5));
        let first = replay.tick();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].id, 0x1);
        assert!(replay.playing);

        // Jump to the end by using a huge speed and sleeping a little.
        replay.speed = 1_000_000.0;
        std::thread::sleep(Duration::from_millis(5));
        let rest = replay.tick();
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].id, 0x2);
        assert!(!replay.playing);
        assert!(replay.finished);

        // Starting again rewinds to the first frame.
        replay.start();
        assert_eq!(replay.pos, 0);
        assert!(replay.playing);
        replay.stop();
        assert!(!replay.playing);
        assert!(!replay.finished);
    }

    #[test]
    fn theme_pref_storage_roundtrip() {
        for t in [ThemePref::System, ThemePref::Light, ThemePref::Dark] {
            assert_eq!(ThemePref::from_key(t.key()), Some(t));
            assert!(!t.label().is_empty());
            // All three map to a distinct egui preference.
            let _ = t.to_egui();
        }
        assert_eq!(ThemePref::from_key("bogus"), None);
        // Light and dark palettes differ so accent colours stay readable.
        let dark = Palette::for_dark(true);
        let light = Palette::for_dark(false);
        assert_ne!(dark.red, light.red);
        assert_ne!(dark.green, light.green);
        assert_ne!(dark.amber, light.amber);
        assert_ne!(dark.gray, light.gray);

        // Applying a preference really switches egui's active visuals.
        let ctx = egui::Context::default();
        ctx.set_theme(ThemePref::Light.to_egui());
        assert!(!ctx.global_style().visuals.dark_mode);
        ctx.set_theme(ThemePref::Dark.to_egui());
        assert!(ctx.global_style().visuals.dark_mode);

        // The table-area background (central panel fill and window clear
        // colour) follows the theme as well.
        let light_style = ctx.style_of(egui::Theme::Light);
        let dark_style = ctx.style_of(egui::Theme::Dark);
        assert_eq!(
            egui::Frame::central_panel(&light_style).fill,
            light_style.visuals.panel_fill
        );
        assert_eq!(
            egui::Frame::central_panel(&dark_style).fill,
            dark_style.visuals.panel_fill
        );
        assert_ne!(light_style.visuals.panel_fill, dark_style.visuals.panel_fill);
        let light_clear = clear_color_for(&light_style.visuals);
        let dark_clear = clear_color_for(&dark_style.visuals);
        assert_ne!(light_clear, dark_clear);
        assert_eq!(light_clear[3], 1.0);
        assert_eq!(dark_clear[3], 1.0);
    }

    #[test]
    fn replay_loads_sample_logs() {
        let crtd = "\
0.000000 CXX GVRET-PC Reverse Engineering Tool Output V2.0.0
0.100000 1R11 00000123 DE AD
0.200000 2T29 18FF50E5 01 02 03
";
        let (fmt, frames) = log::load_reader(&mut Cursor::new(crtd)).unwrap();
        assert_eq!(fmt, LogFormat::Crtd);
        assert_eq!(frames.len(), 2);
    }
}
