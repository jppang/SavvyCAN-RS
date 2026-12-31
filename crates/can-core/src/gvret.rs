//! GVRET serial / TCP protocol (the protocol used by SavvyCAN's `GVRetSerial`
//! connection and by the ESP32RET firmware, including the ESP32 TWAI port).
//!
//! Wire formats (verified against collin80/SavvyCAN `connections/gvretserial.cpp`
//! and collin80/ESP32RET `src/gvret_comm.cpp`, `src/commbuffer.cpp`):
//!
//! Host -> device
//!   `0xE7 0xE7`                     enter binary mode
//!   `0xF1 <cmd> ...`
//!   cmd 0x00 CAN frame:   id[4] (LE, bit31 = extended), bus[1], len[1], data[len], 0x00
//!   cmd 0x01 time sync:   (no body; device replies with its microsecond clock)
//!   cmd 0x09 keepalive:   (no body; device replies F1 09 DE AD)
//!   cmd 0x0C get number of buses
//!   cmd 0x06 get bus parameters, cmd 0x07 get device info, cmd 0x0D get ext buses
//!
//! Device -> host
//!   classic CAN frame (cmd 0x00):
//!     F1 00 | ts[4] LE | id[4] LE (bit31 = extended) | (bus << 4 | len)[1] | data[len] | 0x00
//!   CAN FD frame (cmd 0x14):
//!     F1 14 | ts[4] LE | id[4] LE (bit31 = extended) | len[1] | bus[1] | data[len] | 0x00
//!     (not decoded into a Frame yet; the decoder consumes it and stays in sync)
//!   time sync (cmd 0x01):   F1 01 | device_us[4] LE
//!   keepalive (cmd 0x09):   F1 09 DE AD
//!   num buses (cmd 0x0C):   F1 0C | count
//!   device info (cmd 0x07): F1 07 | build[2] LE | eeprom[1] | filetype[1] | autolog[1] | singlewire[1]
//!   bus params (cmd 0x06):  F1 06 | per bus (2 buses): flags[1] (lo = enabled, hi = listen only), speed[4] LE
//!   ext buses (cmd 0x0D):   F1 0D | 15 bytes
//!   FD settings (cmd 0x16): F1 16 | num_buses | per bus: flags[1] (bit0 capable, bit1 enabled), rate[4] LE

use crate::frame::Frame;

// Command / message IDs (host <-> device).
pub const CMD_SEND_FRAME: u8 = 0x00;
pub const CMD_TIME_SYNC: u8 = 0x01;
pub const CMD_DIG_INPUTS: u8 = 0x02;
pub const CMD_ANALOG_INPUTS: u8 = 0x03;
pub const CMD_SET_DIG_OUT: u8 = 0x04;
pub const CMD_SETUP_CANBUS: u8 = 0x05;
pub const CMD_GET_CANBUS_PARAMS: u8 = 0x06;
pub const CMD_GET_DEVICE_INFO: u8 = 0x07;
pub const CMD_SET_SINGLEWIRE: u8 = 0x08;
pub const CMD_KEEPALIVE: u8 = 0x09;
pub const CMD_SET_SYSTYPE: u8 = 0x0A;
pub const CMD_ECHO_FRAME: u8 = 0x0B;
pub const CMD_GET_NUM_BUSES: u8 = 0x0C;
pub const CMD_GET_EXT_BUSES: u8 = 0x0D;
pub const CMD_SET_EXT_BUSES: u8 = 0x0E;
pub const CMD_SEND_FD_FRAME: u8 = 0x14;
pub const CMD_SETUP_FD: u8 = 0x15;
pub const CMD_GET_FD: u8 = 0x16;

pub const START_BYTE: u8 = 0xF1;
pub const BINARY_MODE: u8 = 0xE7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusParam {
    pub enabled: bool,
    pub listen_only: bool,
    pub speed: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    pub build: u16,
    pub eeprom: u8,
    pub file_type: u8,
    pub auto_log: u8,
    pub single_wire: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FdBusSetting {
    pub capable: bool,
    pub enabled: bool,
    pub rate: u32,
}

/// A decoded message from a GVRET device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceMessage {
    /// A received classic CAN frame. `timestamp_us` is the raw device microsecond
    /// counter (use [`DeviceClock`] to unwrap and rebase it).
    Frame(Frame),
    TimeSync { device_us: u32 },
    DigitalInputs(u8),
    AnalogInputs([u16; 7]),
    BusParams([BusParam; 2]),
    DeviceInfo(DeviceInfo),
    KeepAlive,
    NumBuses(u8),
    ExtBuses([u8; 15]),
    FdSettings(Vec<FdBusSetting>),
}

/// Host commands that request the device to start the GVRET session.
///
/// SavvyCAN sends `E7 E7`, then asks for number of buses, bus parameters, device
/// info, a time sync and finally a keepalive. The device answers `F1 0C` with the
/// bus count (we then ask for extended buses) and the other queries.
pub fn handshake_bytes() -> Vec<u8> {
    vec![
        BINARY_MODE,
        BINARY_MODE,
        START_BYTE,
        CMD_GET_NUM_BUSES,
        START_BYTE,
        CMD_GET_CANBUS_PARAMS,
        START_BYTE,
        CMD_GET_DEVICE_INFO,
        START_BYTE,
        CMD_TIME_SYNC,
        START_BYTE,
        CMD_KEEPALIVE,
    ]
}

pub fn encode_keepalive() -> [u8; 2] {
    [START_BYTE, CMD_KEEPALIVE]
}

pub fn encode_time_sync_request() -> [u8; 2] {
    [START_BYTE, CMD_TIME_SYNC]
}

pub fn encode_get_ext_buses() -> [u8; 2] {
    [START_BYTE, CMD_GET_EXT_BUSES]
}

pub fn encode_get_fd_settings() -> [u8; 2] {
    [START_BYTE, CMD_GET_FD]
}

/// Encode a classic CAN frame for transmission to the device.
///
/// Layout: `F1 00 | id[4] LE (bit31 = ext) | bus | len | data[len] | 0x00`.
pub fn encode_send_frame(frame: &Frame) -> Vec<u8> {
    let len = (frame.len as usize).min(8);
    let mut id_field = frame.id & 0x1FFF_FFFF;
    if frame.extended {
        id_field |= 1 << 31;
    }
    let mut out = Vec::with_capacity(9 + len);
    out.push(START_BYTE);
    out.push(CMD_SEND_FRAME);
    out.extend_from_slice(&id_field.to_le_bytes());
    out.push(frame.bus & 0x03);
    out.push(len as u8);
    out.extend_from_slice(&frame.data[..len]);
    out.push(0x00); // trailing byte (firmware ignores its value)
    out
}

/// Encode a frame the way the device sends it (used by tests and by the built-in
/// mock device). `device_us` is the raw 32-bit microsecond counter.
pub fn encode_device_frame(frame: &Frame, device_us: u32) -> Vec<u8> {
    let len = (frame.len as usize).min(8);
    let mut id_field = frame.id & 0x1FFF_FFFF;
    if frame.extended {
        id_field |= 1 << 31;
    }
    let mut out = Vec::with_capacity(12 + len);
    out.push(START_BYTE);
    out.push(CMD_SEND_FRAME);
    out.extend_from_slice(&device_us.to_le_bytes());
    out.extend_from_slice(&id_field.to_le_bytes());
    out.push(((frame.bus & 0x0F) << 4) | (len as u8 & 0x0F));
    out.extend_from_slice(&frame.data[..len]);
    out.push(0x00);
    out
}

pub fn encode_device_keepalive() -> [u8; 4] {
    [START_BYTE, CMD_KEEPALIVE, 0xDE, 0xAD]
}

pub fn encode_device_time_sync(device_us: u32) -> [u8; 6] {
    let b = device_us.to_le_bytes();
    [START_BYTE, CMD_TIME_SYNC, b[0], b[1], b[2], b[3]]
}

fn le_u32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// Incremental GVRET device-to-host decoder.
///
/// Feed arbitrary chunks of bytes (USB/USB-CDC/TCP read buffers) and collect the
/// decoded messages. The decoder tolerates split reads, leading garbage, unknown
/// commands and CAN FD frames (which are skipped while keeping synchronization).
pub struct Decoder {
    buf: Vec<u8>,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub fn new() -> Self {
        Decoder {
            buf: Vec::with_capacity(4096),
        }
    }

    /// Bytes currently held waiting for the rest of a message.
    pub fn pending_bytes(&self) -> usize {
        self.buf.len()
    }

    pub fn reset(&mut self) {
        self.buf.clear();
    }

    pub fn push(&mut self, data: &[u8]) -> Vec<DeviceMessage> {
        if self.buf.len() > 16 * 1024 {
            // Defensive: a valid stream never accumulates this much.
            self.buf.clear();
        }
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        let mut pos = 0usize;

        loop {
            let rem = &self.buf[pos..];
            if rem.is_empty() {
                break;
            }
            // Resynchronise on the 0xF1 start byte.
            match rem.iter().position(|&b| b == START_BYTE) {
                Some(off) => pos += off,
                None => {
                    pos = self.buf.len();
                    break;
                }
            }
            let rem = &self.buf[pos..];
            if rem.len() < 2 {
                break; // wait for the command byte
            }
            let cmd = rem[1];
            let total = match cmd {
                CMD_SEND_FRAME => {
                    if rem.len() < 11 {
                        break;
                    }
                    let len = ((rem[10] & 0x0F) as usize).min(8);
                    12 + len
                }
                CMD_SEND_FD_FRAME => {
                    if rem.len() < 11 {
                        break;
                    }
                    let len = (rem[10] & 0x7F) as usize;
                    if len > 64 {
                        pos += 1; // malformed, resync
                        continue;
                    }
                    13 + len
                }
                CMD_TIME_SYNC => 6,
                CMD_DIG_INPUTS => 4,
                CMD_ANALOG_INPUTS => 17,
                CMD_GET_CANBUS_PARAMS => 12,
                CMD_GET_DEVICE_INFO => 8,
                CMD_KEEPALIVE => 4,
                CMD_GET_NUM_BUSES => 3,
                CMD_GET_EXT_BUSES => 17,
                CMD_GET_FD => {
                    if rem.len() < 3 {
                        break;
                    }
                    3 + 5 * (rem[2] as usize)
                }
                _ => {
                    // Unknown / host-only command: skip this start byte and rescan.
                    pos += 1;
                    continue;
                }
            };

            if rem.len() < total {
                break; // wait for the rest of this message
            }
            if let Some(msg) = parse_message(&rem[..total]) {
                out.push(msg);
            }
            pos += total;
        }

        if pos > 0 {
            self.buf.drain(..pos);
        }
        out
    }
}

fn parse_message(m: &[u8]) -> Option<DeviceMessage> {
    match m[1] {
        CMD_SEND_FRAME => {
            let ts = le_u32(&m[2..6]);
            let raw_id = le_u32(&m[6..10]);
            let extended = raw_id & 0x8000_0000 != 0;
            let id = raw_id & 0x7FFF_FFFF;
            let bus = (m[10] >> 4) & 0x0F;
            let len = ((m[10] & 0x0F) as usize).min(8);
            let mut data = [0u8; 8];
            data[..len].copy_from_slice(&m[11..11 + len]);
            Some(DeviceMessage::Frame(Frame {
                id,
                extended,
                bus,
                timestamp_us: ts as i64,
                data,
                len: len as u8,
                is_tx: false,
            }))
        }
        // CAN FD frames are parsed for stream synchronization but not surfaced as
        // classic frames. (The TWAI based boards only speak classic CAN anyway.)
        CMD_SEND_FD_FRAME => None,
        CMD_TIME_SYNC => Some(DeviceMessage::TimeSync {
            device_us: le_u32(&m[2..6]),
        }),
        CMD_DIG_INPUTS => Some(DeviceMessage::DigitalInputs(m[2])),
        CMD_ANALOG_INPUTS => {
            let mut vals = [0u16; 7];
            for (i, v) in vals.iter_mut().enumerate() {
                *v = u16::from_le_bytes([m[2 + i * 2], m[3 + i * 2]]);
            }
            Some(DeviceMessage::AnalogInputs(vals))
        }
        CMD_GET_CANBUS_PARAMS => {
            let bus = |off: usize| BusParam {
                enabled: m[off] & 0x0F != 0,
                listen_only: m[off] & 0xF0 != 0,
                speed: le_u32(&m[off + 1..off + 5]),
            };
            Some(DeviceMessage::BusParams([bus(2), bus(7)]))
        }
        CMD_GET_DEVICE_INFO => Some(DeviceMessage::DeviceInfo(DeviceInfo {
            build: u16::from_le_bytes([m[2], m[3]]),
            eeprom: m[4],
            file_type: m[5],
            auto_log: m[6],
            single_wire: m[7],
        })),
        CMD_KEEPALIVE => Some(DeviceMessage::KeepAlive),
        CMD_GET_NUM_BUSES => Some(DeviceMessage::NumBuses(m[2])),
        CMD_GET_EXT_BUSES => {
            let mut raw = [0u8; 15];
            raw.copy_from_slice(&m[2..17]);
            Some(DeviceMessage::ExtBuses(raw))
        }
        CMD_GET_FD => {
            let n = m[2] as usize;
            let mut buses = Vec::with_capacity(n);
            for i in 0..n {
                let off = 3 + 5 * i;
                buses.push(FdBusSetting {
                    capable: m[off] & 0x01 != 0,
                    enabled: m[off] & 0x02 != 0,
                    rate: le_u32(&m[off + 1..off + 5]),
                });
            }
            Some(DeviceMessage::FdSettings(buses))
        }
        _ => None,
    }
}

/// Turns the device's free-running 32-bit microsecond counter into a monotonic
/// time relative to the first received frame.
///
/// The ESP32 `micros()` counter wraps every ~71.6 minutes; this handles the wrap
/// so long captures keep increasing timestamps.
#[derive(Clone, Copy, Debug, Default)]
pub struct DeviceClock {
    last_raw: u32,
    epoch: u64,
    first: Option<u64>,
}

impl DeviceClock {
    pub fn new() -> Self {
        Self::default()
    }

    /// Unwrap a raw counter value into a monotonic 64-bit microsecond value.
    pub fn unwrap(&mut self, raw: u32) -> u64 {
        if raw < self.last_raw && (self.last_raw - raw) > 0x8000_0000 {
            self.epoch += 1u64 << 32;
        }
        self.last_raw = raw;
        self.epoch + raw as u64
    }

    /// Microseconds relative to the first frame passed to this method.
    pub fn frame_time_us(&mut self, raw: u32) -> i64 {
        let abs = self.unwrap(raw);
        let first = *self.first.get_or_insert(abs);
        abs.saturating_sub(first) as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_std() -> Frame {
        Frame::new(0x123, false, 0, 0, &[0xDE, 0xAD, 0xBE, 0xEF], false)
    }

    fn sample_ext() -> Frame {
        Frame::new(
            0x18FF_50E5,
            true,
            1,
            0,
            &[1, 2, 3, 4, 5, 6, 7, 8],
            false,
        )
    }

    #[test]
    fn encode_send_frame_layout() {
        let f = Frame::new(0x123, false, 0, 0, &[0xDE, 0xAD], true);
        assert_eq!(
            encode_send_frame(&f),
            vec![0xF1, 0x00, 0x23, 0x01, 0x00, 0x00, 0x00, 0x02, 0xDE, 0xAD, 0x00]
        );

        let f = Frame::new(0x18FF_50E5, true, 1, 0, &[], false);
        assert_eq!(
            encode_send_frame(&f),
            vec![0xF1, 0x00, 0xE5, 0x50, 0xFF, 0x98, 0x01, 0x00, 0x00]
        );

        // Payload longer than 8 must be truncated.
        let f = Frame::new(0x1, false, 2, 0, &[0u8; 12], false);
        let enc = encode_send_frame(&f);
        assert_eq!(enc.len(), 9 + 8);
        assert_eq!(enc[6], 2);
        assert_eq!(enc[7], 8);
    }

    #[test]
    fn decodes_classic_frames_byte_by_byte() {
        let f1 = sample_std();
        let f2 = sample_ext();
        let bytes_a = encode_device_frame(&f1, 0x1122_3344);
        let bytes_b = encode_device_frame(&f2, 0x5566_7788);

        let mut dec = Decoder::new();
        let mut msgs = Vec::new();
        for b in bytes_a.iter().chain(bytes_b.iter()) {
            msgs.extend(dec.push(&[*b]));
        }
        assert_eq!(dec.pending_bytes(), 0);
        assert_eq!(msgs.len(), 2);
        match &msgs[0] {
            DeviceMessage::Frame(f) => {
                assert_eq!(f.id, 0x123);
                assert!(!f.extended);
                assert_eq!(f.bus, 0);
                assert_eq!(f.timestamp_us, 0x1122_3344);
                assert_eq!(f.payload(), &[0xDE, 0xAD, 0xBE, 0xEF]);
                assert!(!f.is_tx);
            }
            other => panic!("unexpected {other:?}"),
        }
        match &msgs[1] {
            DeviceMessage::Frame(f) => {
                assert_eq!(f.id, 0x18FF_50E5);
                assert!(f.extended);
                assert_eq!(f.bus, 1);
                assert_eq!(f.timestamp_us, 0x5566_7788);
                assert_eq!(f.data, [1, 2, 3, 4, 5, 6, 7, 8]);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn decodes_mixed_messages_with_garbage_and_fd_in_one_chunk() {
        let mut stream: Vec<u8> = Vec::new();
        stream.extend_from_slice(&[0x00, 0xAA, 0xBB]); // garbage
        stream.extend_from_slice(&encode_device_time_sync(0x1234_5678));
        stream.extend_from_slice(&[0xF1, 0x07, 0x34, 0x12, 0x20, 0x00, 0x00, 0x00]); // device info
        stream.extend_from_slice(&encode_device_keepalive());
        stream.extend_from_slice(&[0xF1, 0x0C, 0x02]); // num buses
        stream.extend_from_slice(&[0xF1, 0x7F, 0x99]); // unknown cmd (skipped)

        // A CAN FD frame (cmd 0x14): timestamp, id, len=12, bus=1, 12 data bytes, trailing
        let mut fd = vec![0xF1, 0x14, 0x01, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x80, 12, 1];
        fd.extend(std::iter::repeat(0xAB).take(12));
        fd.push(0x00);
        stream.extend_from_slice(&fd);

        stream.extend_from_slice(&encode_device_frame(&sample_std(), 10));
        stream.extend_from_slice(&[0xF1, 0x09, 0xDE, 0xAD]);

        let mut dec = Decoder::new();
        // Split at arbitrary points to exercise partial reads.
        let mut msgs = Vec::new();
        for chunk in stream.chunks(3) {
            msgs.extend(dec.push(chunk));
        }
        assert_eq!(dec.pending_bytes(), 0);

        // TimeSync, DeviceInfo, KeepAlive, NumBuses, Frame, KeepAlive. The unknown
        // command and the CAN FD frame are skipped without losing synchronization.
        assert_eq!(msgs.len(), 6);
        assert_eq!(
            msgs[0],
            DeviceMessage::TimeSync {
                device_us: 0x1234_5678
            }
        );
        assert_eq!(
            msgs[1],
            DeviceMessage::DeviceInfo(DeviceInfo {
                build: 0x1234,
                eeprom: 0x20,
                file_type: 0,
                auto_log: 0,
                single_wire: 0
            })
        );
        assert_eq!(msgs[2], DeviceMessage::KeepAlive);
        assert_eq!(msgs[3], DeviceMessage::NumBuses(2));
        match &msgs[4] {
            DeviceMessage::Frame(f) => assert_eq!(f.timestamp_us, 10),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(msgs[5], DeviceMessage::KeepAlive);
    }

    #[test]
    fn decodes_bus_params() {
        let bytes = [
            0xF1, 0x06, 0x11, 0x40, 0x1F, 0x00, 0x00, // bus 0: enabled + listen, 8000
            0x02, 0xC0, 0xC6, 0x2D, 0x00, // bus 1: enabled, not listen, 3_000_000
        ];
        let msgs = Decoder::new().push(&bytes);
        assert_eq!(
            msgs,
            vec![DeviceMessage::BusParams([
                BusParam {
                    enabled: true,
                    listen_only: true,
                    speed: 8000
                },
                BusParam {
                    enabled: true,
                    listen_only: false,
                    speed: 3_000_000
                }
            ])]
        );
    }

    #[test]
    fn decodes_ext_buses_and_fd_settings() {
        let mut bytes = vec![0xF1, 0x0D];
        bytes.extend_from_slice(&[0u8; 15]);
        let msgs = Decoder::new().push(&bytes);
        assert_eq!(msgs, vec![DeviceMessage::ExtBuses([0u8; 15])]);

        let mut bytes = vec![0xF1, 0x16, 0x02];
        // bus 0: capable + enabled, 2_000_000; bus 1: capable only, 0
        bytes.extend_from_slice(&[0x03, 0x80, 0x84, 0x1E, 0x00]);
        bytes.extend_from_slice(&[0x01, 0x00, 0x00, 0x00, 0x00]);
        let msgs = Decoder::new().push(&bytes);
        assert_eq!(
            msgs,
            vec![DeviceMessage::FdSettings(vec![
                FdBusSetting {
                    capable: true,
                    enabled: true,
                    rate: 2_000_000
                },
                FdBusSetting {
                    capable: true,
                    enabled: false,
                    rate: 0
                }
            ])]
        );
    }

    #[test]
    fn handshake_layout() {
        assert_eq!(
            handshake_bytes(),
            vec![
                0xE7, 0xE7, 0xF1, 0x0C, 0xF1, 0x06, 0xF1, 0x07, 0xF1, 0x01, 0xF1, 0x09
            ]
        );
        assert_eq!(encode_keepalive(), [0xF1, 0x09]);
    }

    #[test]
    fn device_clock_rebases_and_handles_wrap() {
        let mut c = DeviceClock::new();
        assert_eq!(c.frame_time_us(0xFFFF_FF00), 0);
        assert_eq!(c.frame_time_us(0xFFFF_FF80), 0x80);
        // 0x100 after 0xFFFF_FF80 means the counter wrapped.
        assert_eq!(c.frame_time_us(0x0000_0100), 0x200);
        assert_eq!(c.frame_time_us(0x0000_0100), 0x200);
        assert_eq!(c.frame_time_us(0x0000_0200), 0x300);
    }
}
