//! Classic CAN 2.0 frame type shared by the transports, the UI and the log formats.

/// A classic CAN frame (8 data bytes max).
///
/// `timestamp_us` is microseconds. For live GVRET traffic the transport turns the
/// device's microsecond counter into a time relative to the first received frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub id: u32,
    pub extended: bool,
    pub bus: u8,
    pub timestamp_us: i64,
    pub data: [u8; 8],
    pub len: u8,
    pub is_tx: bool,
}

impl Frame {
    /// Build a frame, truncating payloads longer than 8 bytes.
    pub fn new(id: u32, extended: bool, bus: u8, timestamp_us: i64, data: &[u8], is_tx: bool) -> Self {
        let mut bytes = [0u8; 8];
        let n = data.len().min(8);
        bytes[..n].copy_from_slice(&data[..n]);
        Frame {
            id,
            extended,
            bus,
            timestamp_us,
            data: bytes,
            len: n as u8,
            is_tx,
        }
    }

    pub fn payload(&self) -> &[u8] {
        &self.data[..(self.len as usize).min(8)]
    }

    pub fn dir_char(&self) -> char {
        if self.is_tx {
            'T'
        } else {
            'R'
        }
    }

    /// "00 1A FF" style payload string (empty string for a 0-byte frame).
    pub fn data_hex(&self) -> String {
        let mut s = String::with_capacity(self.len as usize * 3);
        for (i, b) in self.payload().iter().enumerate() {
            if i > 0 {
                s.push(' ');
            }
            s.push_str(&format!("{:02X}", b));
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_truncates_and_formats() {
        let f = Frame::new(0x123, false, 0, 42, &[1, 2, 3, 4, 5, 6, 7, 8, 9], false);
        assert_eq!(f.len, 8);
        assert_eq!(f.data_hex(), "01 02 03 04 05 06 07 08");
        assert_eq!(f.dir_char(), 'R');
        let empty = Frame::new(0x7FF, false, 1, 0, &[], true);
        assert_eq!(empty.len, 0);
        assert_eq!(empty.data_hex(), "");
        assert_eq!(empty.dir_char(), 'T');
    }
}
