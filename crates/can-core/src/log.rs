//! CAN log file formats compatible with SavvyCAN:
//!
//! * **CRTD** (SavvyCAN's native "GVRET-PC" trace format)
//!   ```text
//!   0.000000 CXX GVRET-PC Reverse Engineering Tool Output V0.1.0
//!   0.000000 1R11 00000123 DE AD BE EF
//!   0.000500 2T29 18FF50E5 01 02 03 04 05 06 07 08
//!   ```
//!   Format per data line: `time_seconds bus+1 R|T 11|29 ID_hex data...`
//!   (A time without a decimal point is interpreted as microseconds, like SavvyCAN.)
//!
//! * **SavvyCAN native CSV**
//!   Header `Time Stamp,ID,Extended,Dir,Bus,LEN,D1,...,D8`, rows in microseconds.
//!   Both the v1 header (no `Dir` column) and the v2 header are understood.
//!
//! * **candump** (`(timestamp) iface ID#DATA`, and the human `iface ID [len] data...` form)
//!
//! CRTD and native CSV can be both loaded and saved; candump is loadable and savable.

use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use crate::frame::Frame;

pub const NATIVE_CSV_HEADER: &str =
    "Time Stamp,ID,Extended,Dir,Bus,LEN,D1,D2,D3,D4,D5,D6,D7,D8";

pub const CRTD_HEADER_SUFFIX: &str = "CXX GVRET-PC Reverse Engineering Tool Output V0.1.0";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogFormat {
    Crtd,
    NativeCsv,
    Candump,
}

impl LogFormat {
    pub fn label(self) -> &'static str {
        match self {
            LogFormat::Crtd => "CRTD (SavvyCAN)",
            LogFormat::NativeCsv => "CSV (SavvyCAN)",
            LogFormat::Candump => "candump",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            LogFormat::Crtd => "crtd",
            LogFormat::NativeCsv => "csv",
            LogFormat::Candump => "log",
        }
    }
}

// ---------------------------------------------------------------------------
// Saving
// ---------------------------------------------------------------------------

/// Write the CRTD header for a file whose first frame timestamp is `first_ts_us`.
pub fn write_crtd_header<W: Write>(w: &mut W, first_ts_us: i64) -> io::Result<()> {
    writeln!(
        w,
        "{:.6} {}",
        first_ts_us as f64 / 1_000_000.0,
        CRTD_HEADER_SUFFIX
    )
}

/// Write one CRTD data line (matching SavvyCAN's `saveCRTDFile` layout).
pub fn write_crtd_frame<W: Write>(w: &mut W, f: &Frame) -> io::Result<()> {
    write!(
        w,
        "{:.6} {}{}{} {:08X} ",
        f.timestamp_us as f64 / 1_000_000.0,
        f.bus + 1,
        f.dir_char(),
        if f.extended { "29" } else { "11" },
        f.id
    )?;
    for b in f.payload() {
        write!(w, "{:02X} ", b)?;
    }
    w.write_all(b"\n")
}

/// Write one SavvyCAN native CSV data row.
pub fn write_native_csv_frame<W: Write>(w: &mut W, f: &Frame) -> io::Result<()> {
    write!(
        w,
        "{},{:08X},{},{},{},{}",
        f.timestamp_us,
        f.id,
        if f.extended { "true" } else { "false" },
        if f.is_tx { "Tx" } else { "Rx" },
        f.bus,
        f.len
    )?;
    for i in 0..8 {
        let b = if i < f.len as usize { f.data[i] } else { 0 };
        write!(w, ",{:02X}", b)?;
    }
    w.write_all(b"\n")
}

/// Write one candump line: `(seconds) canN ID#DATA`.
pub fn write_candump_frame<W: Write>(w: &mut W, f: &Frame) -> io::Result<()> {
    write!(
        w,
        "({:.6}) can{} ",
        f.timestamp_us as f64 / 1_000_000.0,
        f.bus
    )?;
    if f.extended {
        write!(w, "{:08X}#", f.id)?;
    } else {
        write!(w, "{:03X}#", f.id)?;
    }
    for b in f.payload() {
        write!(w, "{:02X}", b)?;
    }
    w.write_all(b"\n")
}

pub fn save_writer<W: Write>(w: &mut W, format: LogFormat, frames: &[Frame]) -> io::Result<()> {
    match format {
        LogFormat::Crtd => {
            let first = frames.first().map(|f| f.timestamp_us).unwrap_or(0);
            write_crtd_header(w, first)?;
            for f in frames {
                write_crtd_frame(w, f)?;
            }
        }
        LogFormat::NativeCsv => {
            writeln!(w, "{}", NATIVE_CSV_HEADER)?;
            for f in frames {
                write_native_csv_frame(w, f)?;
            }
        }
        LogFormat::Candump => {
            for f in frames {
                write_candump_frame(w, f)?;
            }
        }
    }
    Ok(())
}

pub fn save_file(path: &Path, format: LogFormat, frames: &[Frame]) -> io::Result<()> {
    let file = File::create(path)?;
    let mut w = BufWriter::new(file);
    save_writer(&mut w, format, frames)?;
    w.flush()
}

// ---------------------------------------------------------------------------
// Loading
// ---------------------------------------------------------------------------

/// Load a log file, auto-detecting the format from its content.
pub fn load_file(path: &Path) -> Result<(LogFormat, Vec<Frame>), String> {
    let file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut reader = BufReader::new(file);
    load_reader(&mut reader)
}

/// Load a log from any buffered reader, auto-detecting the format.
pub fn load_reader<R: BufRead>(reader: &mut R) -> Result<(LogFormat, Vec<Frame>), String> {
    let first = loop {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("read error: {e}"))?;
        if n == 0 {
            return Err("empty file".into());
        }
        if !line.trim().is_empty() {
            break line;
        }
    };

    let format = detect_format(&first)?;
    let mut frames = Vec::new();
    match format {
        LogFormat::Crtd => parse_crtd(&first, reader, &mut frames)?,
        LogFormat::NativeCsv => parse_native_csv(&first, reader, &mut frames)?,
        LogFormat::Candump => parse_candump(&first, reader, &mut frames)?,
    }
    Ok((format, frames))
}

fn detect_format(first: &str) -> Result<LogFormat, String> {
    let up = first.to_ascii_uppercase();
    if up.contains("TIME STAMP") && up.contains("EXTENDED") && up.contains("D1") {
        return Ok(LogFormat::NativeCsv);
    }
    if up.contains("CXX GVRET") || up.contains("GVRET-PC") {
        return Ok(LogFormat::Crtd);
    }
    if looks_like_candump(first) {
        return Ok(LogFormat::Candump);
    }
    let preview: String = first.trim().chars().take(70).collect();
    Err(format!("unrecognized log format (first line: {preview})"))
}

fn looks_like_candump(line: &str) -> bool {
    let t = line.trim();
    if t.starts_with('(') {
        return t.contains(')');
    }
    let toks: Vec<&str> = t.split_whitespace().collect();
    if toks.len() >= 3 && toks[2].starts_with('[') && toks[2].ends_with(']') {
        return true;
    }
    if toks.len() >= 2 && toks[1].contains('#') && toks[0].chars().any(|c| c.is_ascii_alphabetic()) {
        return true;
    }
    false
}

fn parse_hex_u32(tok: &str) -> Result<u32, String> {
    let t = tok
        .trim()
        .trim_matches(',')
        .trim_start_matches("0x")
        .trim_start_matches("0X");
    u32::from_str_radix(t, 16).map_err(|_| format!("invalid hex value '{tok}'"))
}

fn parse_hex_u8(tok: &str) -> Result<u8, String> {
    let t = tok
        .trim()
        .trim_matches(',')
        .trim_start_matches("0x")
        .trim_start_matches("0X");
    u8::from_str_radix(t, 16).map_err(|_| format!("invalid hex byte '{tok}'"))
}

fn parse_time_to_us(tok: &str) -> Result<i64, String> {
    if tok.contains('.') || tok.contains('e') || tok.contains('E') {
        let secs: f64 = tok.parse().map_err(|_| format!("invalid time '{tok}'"))?;
        Ok((secs * 1_000_000.0).round() as i64)
    } else if tok.len() > 12 {
        // Very large integer: likely nanoseconds or a malformed value; treat as µs.
        tok.parse::<i64>().map_err(|_| format!("invalid time '{tok}'"))
    } else {
        tok.parse::<i64>().map_err(|_| format!("invalid time '{tok}'"))
    }
}

// --- CRTD -------------------------------------------------------------------

fn parse_crtd<R: BufRead>(header: &str, reader: &mut R, out: &mut Vec<Frame>) -> Result<(), String> {
    let _ = header; // header line is informational only
    let mut line = String::new();
    let mut lineno = 1usize;
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("read error: {e}"))?;
        if n == 0 {
            break;
        }
        lineno += 1;
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some(f) = parse_crtd_line(t).map_err(|e| format!("CRTD line {lineno}: {e}"))? {
            out.push(f);
        }
    }
    Ok(())
}

fn parse_crtd_line(line: &str) -> Result<Option<Frame>, String> {
    let toks: Vec<&str> = line.split_whitespace().collect();
    if toks.len() < 3 {
        return Ok(None);
    }
    let ts_us = parse_time_to_us(toks[0])?;

    // Direction token: optional leading bus digits (1-based), then R/T, then
    // optional "11"/"29" (e.g. "1R11", "2T29", "R29").
    let d = toks[1];
    let bytes = d.as_bytes();
    let mut idx = 0usize;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        idx += 1;
    }
    let bus = if idx > 0 {
        let n: u32 = d[..idx]
            .parse()
            .map_err(|_| format!("invalid bus in '{d}'"))?;
        n.saturating_sub(1).min(255) as u8
    } else {
        0
    };
    if idx >= bytes.len() {
        return Ok(None);
    }
    let is_tx = match bytes[idx] {
        b'R' | b'r' => false,
        b'T' | b't' => true,
        _ => return Ok(None),
    };
    let rest = &d[idx + 1..];
    let extended = match rest {
        "" | "11" => false,
        "29" => true,
        _ => return Ok(None),
    };

    let id = parse_hex_u32(toks[2])?;
    let mut data = [0u8; 8];
    let mut len = 0usize;
    for tok in toks.iter().skip(3) {
        if len >= 8 {
            break;
        }
        data[len] = parse_hex_u8(tok)?;
        len += 1;
    }
    Ok(Some(Frame {
        id,
        extended: extended || id > 0x7FF,
        bus,
        timestamp_us: ts_us,
        data,
        len: len as u8,
        is_tx,
    }))
}

// --- SavvyCAN native CSV ------------------------------------------------------

fn parse_native_csv<R: BufRead>(
    header: &str,
    reader: &mut R,
    out: &mut Vec<Frame>,
) -> Result<(), String> {
    let header_up = header.to_ascii_uppercase();
    // v2 headers contain a Dir column: "Time Stamp,ID,Extended,Dir,Bus,LEN,..."
    let has_dir = header_up.contains(",DIR,");

    let mut line = String::new();
    let mut lineno = 1usize;
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("read error: {e}"))?;
        if n == 0 {
            break;
        }
        lineno += 1;
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let toks: Vec<&str> = t.split(',').map(|s| s.trim()).collect();
        if toks.len() < 5 {
            return Err(format!("CSV line {lineno}: too few columns"));
        }
        let ts_us = toks[0]
            .parse::<i64>()
            .or_else(|_| {
                toks[0]
                    .parse::<f64>()
                    .map(|s| (s * 1_000_000.0).round() as i64)
            })
            .map_err(|_| format!("CSV line {lineno}: invalid timestamp '{}'", toks[0]))?;
        let id = parse_hex_u32(toks[1]).map_err(|e| format!("CSV line {lineno}: {e}"))?;
        let extended = toks[2].eq_ignore_ascii_case("true") || id > 0x7FF;
        let (is_tx, bus_i, len_i) = if has_dir {
            let tx = toks[3].eq_ignore_ascii_case("tx");
            (tx, 4usize, 5usize)
        } else {
            (false, 3usize, 4usize)
        };
        let bus: u8 = toks
            .get(bus_i)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let len: usize = toks
            .get(len_i)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0)
            .min(8);
        let mut data = [0u8; 8];
        for (i, slot) in data.iter_mut().enumerate().take(len) {
            if let Some(tok) = toks.get(len_i + 1 + i) {
                if tok.is_empty() {
                    continue;
                }
                *slot = parse_hex_u8(tok).map_err(|e| format!("CSV line {lineno}: {e}"))?;
            }
        }
        out.push(Frame {
            id,
            extended,
            bus,
            timestamp_us: ts_us,
            data,
            len: len as u8,
            is_tx,
        });
    }
    Ok(())
}

// --- candump -------------------------------------------------------------------

fn parse_candump<R: BufRead>(first: &str, reader: &mut R, out: &mut Vec<Frame>) -> Result<(), String> {
    let mut last_ts: Option<i64> = None;

    fn handle(
        line: &str,
        lineno: usize,
        out: &mut Vec<Frame>,
        last_ts: &mut Option<i64>,
    ) -> Result<(), String> {
        let raw = match parse_candump_line(line).map_err(|e| format!("candump line {lineno}: {e}"))? {
            Some(r) => r,
            None => return Ok(()),
        };
        let ts = match raw.ts_us {
            Some(t) => t,
            None => last_ts.map(|t| t + 1_000).unwrap_or(0),
        };
        *last_ts = Some(ts);
        let mut data = [0u8; 8];
        let n = raw.data.len().min(8);
        data[..n].copy_from_slice(&raw.data[..n]);
        out.push(Frame {
            id: raw.id,
            extended: raw.extended,
            bus: raw.bus,
            timestamp_us: ts,
            data,
            len: n as u8,
            is_tx: false,
        });
        Ok(())
    }

    handle(first, 1, out, &mut last_ts)?;
    let mut line = String::new();
    let mut lineno = 1usize;
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("read error: {e}"))?;
        if n == 0 {
            break;
        }
        lineno += 1;
        handle(&line, lineno, out, &mut last_ts)?;
    }
    Ok(())
}

struct RawCandump {
    ts_us: Option<i64>,
    bus: u8,
    id: u32,
    extended: bool,
    data: Vec<u8>,
}

fn parse_candump_line(line: &str) -> Result<Option<RawCandump>, String> {
    let t = line.trim();
    if t.is_empty() || t.starts_with('#') {
        return Ok(None);
    }

    let (ts_us, rest) = if t.starts_with('(') {
        let close = t.find(')').ok_or_else(|| "missing ')'".to_string())?;
        let ts: f64 = t[1..close]
            .parse()
            .map_err(|_| format!("invalid timestamp '{}'", &t[1..close]))?;
        (Some((ts * 1_000_000.0).round() as i64), t[close + 1..].trim())
    } else {
        (None, t)
    };

    let toks: Vec<&str> = rest.split_whitespace().collect();
    if toks.len() < 2 {
        return Ok(None);
    }
    let bus = interface_bus(toks[0]);

    // candump -L style: "123#DEADBEEF" / "18FF50E5#0102" / "123#"
    if let Some(hash_pos) = toks[1].find('#') {
        let id_str = &toks[1][..hash_pos];
        let payload = &toks[1][hash_pos + 1..];
        let id = u32::from_str_radix(id_str, 16).map_err(|_| format!("invalid id '{id_str}'"))?;
        let extended = id_str.len() > 3 || id > 0x7FF;
        let mut data = Vec::new();
        if !payload.is_empty()
            && !payload.starts_with('R')
            && !payload.starts_with('r')
            && payload.len() % 2 == 0
            && payload.chars().all(|c| c.is_ascii_hexdigit())
        {
            let bytes = payload.as_bytes();
            for pair in bytes.chunks(2) {
                let s = std::str::from_utf8(pair).map_err(|_| "invalid payload".to_string())?;
                data.push(u8::from_str_radix(s, 16).map_err(|_| format!("invalid byte '{s}'"))?);
            }
        } else if !payload.is_empty() && !payload.starts_with('R') && !payload.starts_with('r') {
            return Err(format!("invalid payload '{payload}'"));
        }
        return Ok(Some(RawCandump {
            ts_us,
            bus,
            id,
            extended,
            data,
        }));
    }

    // Human candump style: "can0  123   [8]  11 22 33 ..."
    if toks.len() >= 3 && toks[2].starts_with('[') && toks[2].ends_with(']') {
        let id_str = toks[1];
        let id = u32::from_str_radix(id_str, 16).map_err(|_| format!("invalid id '{id_str}'"))?;
        let len: usize = toks[2][1..toks[2].len() - 1]
            .parse()
            .map_err(|_| format!("invalid length '{}'", toks[2]))?;
        let extended = id_str.len() > 3 || id > 0x7FF;
        let mut data = Vec::new();
        for tok in toks.iter().skip(3).take(len) {
            match u8::from_str_radix(tok.trim_end_matches(','), 16) {
                Ok(b) => data.push(b),
                Err(_) => break,
            }
        }
        return Ok(Some(RawCandump {
            ts_us,
            bus,
            id,
            extended,
            data,
        }));
    }

    Err(format!("unrecognized candump line: {line}"))
}

/// "can0" -> 0, "can1" -> 1, "vcan0" -> 0, unknown -> 0.
fn interface_bus(iface: &str) -> u8 {
    let digits: String = iface
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    digits.parse().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn sample_frames() -> Vec<Frame> {
        vec![
            Frame::new(0x123, false, 0, 0, &[0xDE, 0xAD, 0xBE, 0xEF], false),
            Frame::new(
                0x18FF_50E5,
                true,
                1,
                500_000,
                &[1, 2, 3, 4, 5, 6, 7, 8],
                true,
            ),
            Frame::new(0x7FF, false, 0, 1_234_567, &[], false),
            Frame::new(0x100, false, 3, 2_000_000, &[0x11; 8], false),
        ]
    }

    fn roundtrip(format: LogFormat) -> Vec<Frame> {
        let frames = sample_frames();
        let mut buf = Vec::new();
        save_writer(&mut buf, format, &frames).unwrap();
        let (detected, loaded) = load_reader(&mut Cursor::new(&buf)).unwrap();
        assert_eq!(detected, format);
        loaded
    }

    #[test]
    fn crtd_roundtrip_exact_lines() {
        let frames = sample_frames();
        let mut buf = Vec::new();
        save_writer(&mut buf, LogFormat::Crtd, &frames).unwrap();
        let text = String::from_utf8(buf.clone()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            "0.000000 CXX GVRET-PC Reverse Engineering Tool Output V0.1.0"
        );
        assert_eq!(lines[1], "0.000000 1R11 00000123 DE AD BE EF ");
        assert_eq!(
            lines[2],
            "0.500000 2T29 18FF50E5 01 02 03 04 05 06 07 08 "
        );
        assert_eq!(lines[3], "1.234567 1R11 000007FF ");
        assert_eq!(lines[4], "2.000000 4R11 00000100 11 11 11 11 11 11 11 11 ");

        let loaded = roundtrip(LogFormat::Crtd);
        // 1.234567 s was written with 6 decimals, so it round-trips exactly.
        assert_eq!(loaded, frames);
    }

    #[test]
    fn crtd_loads_combined_and_unbusied_dir_tokens() {
        let data = "\
0.100000 CXX GVRET-PC Reverse Engineering Tool Output V2.0.0
0.200000 1R29 18FF50E5 01 02
0.300000 T11 123
0.400000 2T11 456 7F
";
        let (fmt, frames) = load_reader(&mut Cursor::new(data)).unwrap();
        assert_eq!(fmt, LogFormat::Crtd);
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].bus, 0);
        assert!(frames[0].extended);
        assert!(!frames[0].is_tx);
        assert_eq!(frames[0].id, 0x18FF_50E5);
        assert_eq!(frames[0].payload(), &[1, 2]);
        assert_eq!(frames[0].timestamp_us, 200_000);

        assert_eq!(frames[1].bus, 0);
        assert!(frames[1].is_tx);
        assert_eq!(frames[1].id, 0x123);
        assert_eq!(frames[1].payload(), &[]);

        assert_eq!(frames[2].bus, 1);
        assert!(frames[2].is_tx);
        assert_eq!(frames[2].id, 0x456);
        assert_eq!(frames[2].payload(), &[0x7F]);
    }

    #[test]
    fn native_csv_roundtrip() {
        let frames = sample_frames();
        let mut buf = Vec::new();
        save_writer(&mut buf, LogFormat::NativeCsv, &frames).unwrap();
        let text = String::from_utf8(buf).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next().unwrap(), NATIVE_CSV_HEADER);
        assert_eq!(
            lines.next().unwrap(),
            "0,00000123,false,Rx,0,4,DE,AD,BE,EF,00,00,00,00"
        );
        assert_eq!(
            lines.next().unwrap(),
            "500000,18FF50E5,true,Tx,1,8,01,02,03,04,05,06,07,08"
        );
        assert_eq!(roundtrip(LogFormat::NativeCsv), frames);
    }

    #[test]
    fn native_csv_loads_v1_header_without_dir() {
        let data = "\
Time Stamp,ID,Extended,Bus,LEN,D1,D2,D3,D4,D5,D6,D7,D8
1000,00000123,false,0,2,AA,BB,00,00,00,00,00,00
5000,000007FF,false,1,0,00,00,00,00,00,00,00,00
";
        let (fmt, frames) = load_reader(&mut Cursor::new(data)).unwrap();
        assert_eq!(fmt, LogFormat::NativeCsv);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].timestamp_us, 1000);
        assert_eq!(frames[0].payload(), &[0xAA, 0xBB]);
        assert_eq!(frames[1].bus, 1);
        assert_eq!(frames[1].len, 0);
    }

    #[test]
    fn candump_roundtrip_and_human_format() {
        let frames = sample_frames();
        let mut buf = Vec::new();
        save_writer(&mut buf, LogFormat::Candump, &frames).unwrap();
        let text = String::from_utf8(buf).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "(0.000000) can0 123#DEADBEEF");
        assert_eq!(lines[1], "(0.500000) can1 18FF50E5#0102030405060708");
        assert_eq!(lines[2], "(1.234567) can0 7FF#");
        let loaded = roundtrip(LogFormat::Candump);
        // candump has no direction column: every loaded frame is a received frame.
        let mut expected = frames.clone();
        for f in &mut expected {
            f.is_tx = false;
        }
        assert_eq!(loaded, expected);

        let human = "\
can0  100   [2]  11 22
(1700000000.123456) can0 123#DEADBEEF
(1700000000.123600) can0 18FF50E5#0102
";
        let (fmt, frames) = load_reader(&mut Cursor::new(human)).unwrap();
        assert_eq!(fmt, LogFormat::Candump);
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].id, 0x100);
        assert_eq!(frames[0].payload(), &[0x11, 0x22]);
        assert_eq!(frames[0].timestamp_us, 0);
        assert_eq!(frames[1].timestamp_us, 1_700_000_000_123_456);
        assert_eq!(frames[1].id, 0x123);
        assert_eq!(frames[1].payload(), &[0xDE, 0xAD, 0xBE, 0xEF]);
        assert_eq!(frames[2].timestamp_us, 1_700_000_000_123_600);
        assert!(frames[2].extended);
        assert_eq!(frames[2].payload(), &[1, 2]);
    }

    #[test]
    fn rejects_unknown_format() {
        let err = load_reader(&mut Cursor::new("hello world\n")).unwrap_err();
        assert!(err.contains("unrecognized log format"));
        let err = load_reader(&mut Cursor::new("")).unwrap_err();
        assert!(err.contains("empty file"));
    }
}
