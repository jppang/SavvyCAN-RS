//! GVRET transport layer: opens a serial port (ESP32 UART bridge or native USB
//! CDC) or a TCP connection (ESP32RET WiFi server, port 23), performs the GVRET
//! handshake, decodes incoming frames and forwards frames to send.
//!
//! One background thread owns the socket/serial port. It polls for outgoing
//! commands with a short read timeout, so no extra threads or async runtime are
//! required.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use can_core::frame::Frame;
use can_core::gvret::{
    self, BusParam, Decoder, DeviceClock, DeviceInfo, DeviceMessage, FdBusSetting,
};
use serialport::SerialPort;

pub enum ConnCommand {
    SendFrame(Frame),
    Shutdown,
}

#[derive(Debug)]
pub enum ConnEvent {
    Connected(String),
    Disconnected(String),
    Status(String),
    Frame(Frame),
    DeviceInfo(DeviceInfo),
    BusParams([BusParam; 2]),
    NumBuses(u8),
    TimeSync { device_us: u32 },
    FdSettings(Vec<FdBusSetting>),
}

pub enum TransportKind {
    Tcp { host: String, port: u16 },
    Serial { port: String, baud: u32 },
}

impl TransportKind {
    pub fn description(&self) -> String {
        match self {
            TransportKind::Tcp { host, port } => format!("TCP {host}:{port}"),
            TransportKind::Serial { port, baud } => format!("{port} @ {baud}"),
        }
    }
}

/// Handle to a running connection thread.
pub struct Connection {
    pub cmd_tx: Sender<ConnCommand>,
    pub evt_rx: Receiver<ConnEvent>,
    _handle: JoinHandle<()>,
}

impl Connection {
    pub fn spawn(kind: TransportKind) -> Connection {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();
        let _handle = thread::Builder::new()
            .name("gvret-connection".into())
            .spawn(move || run(kind, cmd_rx, evt_tx))
            .expect("spawn connection thread");
        Connection {
            cmd_tx,
            evt_rx,
            _handle,
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // The thread notices the shutdown command or the closed command channel
        // at its next poll (<= ~50 ms). We detach instead of blocking the UI.
        let _ = self.cmd_tx.send(ConnCommand::Shutdown);
    }
}

enum Transport {
    Tcp(TcpStream),
    Serial(Box<dyn SerialPort>),
}

fn io_is_timeout(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
    )
}

fn serial_is_timeout(e: &io::Error) -> bool {
    // `serialport::SerialPort::read` returns `std::io::Error`, which on POSIX
    // surfaces timeouts as `WouldBlock`/`TimedOut`.
    io_is_timeout(e)
}

impl Transport {
    /// Returns `Ok(0)` when the read timed out (no data available).
    /// For TCP, a 0-byte read means the peer closed the connection and is
    /// reported as an error so the connection loop terminates.
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        match self {
            Transport::Tcp(s) => match s.read(buf) {
                Ok(0) => Err("TCP connection closed by peer".into()),
                Ok(n) => Ok(n),
                Err(e) if io_is_timeout(&e) => Ok(0),
                Err(e) => Err(format!("TCP read error: {e}")),
            },
            Transport::Serial(p) => match p.read(buf) {
                Ok(n) => Ok(n),
                Err(e) if serial_is_timeout(&e) => Ok(0),
                Err(e) => Err(format!("serial read error: {e}")),
            },
        }
    }

    fn write_all(&mut self, data: &[u8]) -> Result<(), String> {
        match self {
            Transport::Tcp(s) => s
                .write_all(data)
                .map_err(|e| format!("TCP write error: {e}")),
            Transport::Serial(p) => p
                .write_all(data)
                .map_err(|e| format!("serial write error: {e}")),
        }
    }
}

fn open(
    kind: &TransportKind,
    cmd_rx: &Receiver<ConnCommand>,
    evt_tx: &Sender<ConnEvent>,
) -> Result<Transport, String> {
    match kind {
        TransportKind::Tcp { host, port } => {
            // Treat the host field as "host" or "host:port"; port is the default.
            let (h, p) = match host.rsplit_once(':') {
                Some((h, p)) if p.parse::<u16>().is_ok() && !h.contains(':') => {
                    (h.to_string(), p.parse::<u16>().unwrap())
                }
                _ => (host.clone(), *port),
            };
            let addr_str = format!("{h}:{p}");
            let addrs: Vec<_> = addr_str
                .to_socket_addrs()
                .map_err(|e| format!("resolve {addr_str}: {e}"))?
                .collect();
            if addrs.is_empty() {
                return Err(format!("no address for {addr_str}"));
            }
            let mut last_err = String::new();
            for addr in addrs {
                match TcpStream::connect_timeout(&addr, Duration::from_secs(3)) {
                    Ok(s) => {
                        let _ = s.set_nodelay(true);
                        let _ = s.set_read_timeout(Some(Duration::from_millis(20)));
                        let _ = s.set_write_timeout(Some(Duration::from_millis(1000)));
                        return Ok(Transport::Tcp(s));
                    }
                    Err(e) => last_err = format!("connect {addr}: {e}"),
                }
            }
            Err(last_err)
        }
        TransportKind::Serial { port, baud } => {
            let mut p = serialport::new(port.as_str(), *baud)
                .data_bits(serialport::DataBits::Eight)
                .parity(serialport::Parity::None)
                .stop_bits(serialport::StopBits::One)
                .flow_control(serialport::FlowControl::None)
                .timeout(Duration::from_millis(20))
                .open()
                .map_err(|e| format!("open {port}: {e}"))?;
            // Same setup as SavvyCAN's ESP32 serial mode: no flow control and
            // DTR/RTS low (ESP32 dev boards use them for reset/boot selection).
            let _ = p.write_data_terminal_ready(false);
            let _ = p.write_request_to_send(false);
            let _ = evt_tx.send(ConnEvent::Status(format!(
                "Opened {port}, waiting for device..."
            )));
            // Native USB CDC and UART-bridge boards may reboot when the port is
            // opened; SavvyCAN waits 3 s before talking, so do the same.
            let wait_until = Instant::now() + Duration::from_secs(3);
            while Instant::now() < wait_until {
                match cmd_rx.try_recv() {
                    Ok(ConnCommand::Shutdown) | Err(TryRecvError::Disconnected) => {
                        return Err("cancelled".into());
                    }
                    Ok(ConnCommand::SendFrame(_)) => {}
                    Err(TryRecvError::Empty) => {}
                }
                thread::sleep(Duration::from_millis(50));
            }
            Ok(Transport::Serial(p))
        }
    }
}

fn run(kind: TransportKind, cmd_rx: Receiver<ConnCommand>, evt_tx: Sender<ConnEvent>) {
    let mut transport = match open(&kind, &cmd_rx, &evt_tx) {
        Ok(t) => t,
        Err(e) => {
            let _ = evt_tx.send(ConnEvent::Disconnected(e));
            return;
        }
    };

    if let Err(e) = transport.write_all(&gvret::handshake_bytes()) {
        let _ = evt_tx.send(ConnEvent::Disconnected(format!(
            "handshake write failed: {e}"
        )));
        return;
    }
    let _ = evt_tx.send(ConnEvent::Connected(kind.description()));

    let mut decoder = Decoder::new();
    let mut buf = [0u8; 8192];
    let mut clock = DeviceClock::new();
    let mut last_keepalive = Instant::now();
    let mut last_ka_reply = Instant::now();
    let mut warned_no_keepalive = false;

    loop {
        // Outgoing frames / shutdown from the UI.
        let mut shutting_down = false;
        loop {
            match cmd_rx.try_recv() {
                Ok(ConnCommand::SendFrame(frame)) => {
                    let bytes = gvret::encode_send_frame(&frame);
                    if let Err(e) = transport.write_all(&bytes) {
                        let _ = evt_tx.send(ConnEvent::Disconnected(format!("write failed: {e}")));
                        return;
                    }
                }
                Ok(ConnCommand::Shutdown) | Err(TryRecvError::Disconnected) => {
                    shutting_down = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if shutting_down {
            return;
        }

        // Keepalive at 4 Hz like SavvyCAN (the device answers F1 09 DE AD).
        let now = Instant::now();
        if now.duration_since(last_keepalive) >= Duration::from_millis(250) {
            last_keepalive = now;
            if let Err(e) = transport.write_all(&gvret::encode_keepalive()) {
                let _ = evt_tx.send(ConnEvent::Disconnected(format!(
                    "keepalive write failed: {e}"
                )));
                return;
            }
            if last_ka_reply.elapsed() > Duration::from_millis(3000) && !warned_no_keepalive {
                warned_no_keepalive = true;
                let _ = evt_tx.send(ConnEvent::Status(
                    "No reply to GVRET keepalive yet (is the device in GVRET binary mode?)"
                        .into(),
                ));
            }
        }

        match transport.read(&mut buf) {
            Ok(0) => {}
            Ok(n) => {
                for msg in decoder.push(&buf[..n]) {
                    match msg {
                        DeviceMessage::Frame(mut frame) => {
                            frame.timestamp_us = clock.frame_time_us(frame.timestamp_us as u32);
                            let _ = evt_tx.send(ConnEvent::Frame(frame));
                        }
                        DeviceMessage::TimeSync { device_us } => {
                            let _ = evt_tx.send(ConnEvent::TimeSync { device_us });
                        }
                        DeviceMessage::DeviceInfo(info) => {
                            let _ = evt_tx.send(ConnEvent::DeviceInfo(info));
                        }
                        DeviceMessage::BusParams(params) => {
                            let _ = evt_tx.send(ConnEvent::BusParams(params));
                        }
                        DeviceMessage::NumBuses(count) => {
                            let _ = evt_tx.send(ConnEvent::NumBuses(count));
                            if count > 2 {
                                let _ = transport.write_all(&gvret::encode_get_ext_buses());
                            }
                        }
                        DeviceMessage::KeepAlive => {
                            last_ka_reply = Instant::now();
                            warned_no_keepalive = false;
                        }
                        DeviceMessage::FdSettings(settings) => {
                            let _ = evt_tx.send(ConnEvent::FdSettings(settings));
                        }
                        DeviceMessage::DigitalInputs(_)
                        | DeviceMessage::AnalogInputs(_)
                        | DeviceMessage::ExtBuses(_) => {}
                    }
                }
            }
            Err(e) => {
                let _ = evt_tx.send(ConnEvent::Disconnected(e));
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn collect_until<F: Fn(&ConnEvent) -> bool>(
        rx: &Receiver<ConnEvent>,
        pred: F,
        timeout: Duration,
    ) -> Vec<ConnEvent> {
        let deadline = Instant::now() + timeout;
        let mut out = Vec::new();
        while Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(ev) => {
                    let done = pred(&ev);
                    out.push(ev);
                    if done {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        out
    }

    #[test]
    fn tcp_transport_roundtrip() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let first = Frame::new(0x123, false, 0, 0, &[0xDE, 0xAD, 0xBE, 0xEF], false);
        let second = Frame::new(0x18FF_50E5, true, 1, 0, &[1, 2, 3, 4, 5, 6, 7, 8], false);
        let to_send = Frame::new(0x321, false, 0, 0, &[0x11, 0x22], true);
        let expected_cmd = gvret::encode_send_frame(&to_send);
        let expected_on_server = expected_cmd.clone();

        let (server_tx, server_rx) = mpsc::channel::<Vec<u8>>();
        let server = thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            sock.set_read_timeout(Some(Duration::from_millis(10))).unwrap();
            sock.set_write_timeout(Some(Duration::from_secs(2))).unwrap();

            // 1. Read the handshake.
            let want = gvret::handshake_bytes();
            let mut hs = vec![0u8; want.len()];
            let mut got = 0usize;
            let deadline = Instant::now() + Duration::from_secs(3);
            while got < hs.len() && Instant::now() < deadline {
                match sock.read(&mut hs[got..]) {
                    Ok(0) => {}
                    Ok(n) => got += n,
                    Err(e) if io_is_timeout(&e) => {}
                    Err(e) => panic!("server handshake read failed: {e}"),
                }
            }
            assert_eq!(got, hs.len(), "handshake not received");
            assert_eq!(hs, want);

            // 2. Reply with device info, keepalive, a frame, time sync and a second
            //    frame; split the writes to exercise stream reassembly.
            let mut reply = Vec::new();
            reply.extend_from_slice(&[0xF1, 0x07, 0x34, 0x12, 0x20, 0, 0, 0]);
            reply.extend_from_slice(&gvret::encode_device_keepalive());
            reply.extend_from_slice(&gvret::encode_device_frame(&first, 5_000_000));
            reply.extend_from_slice(&gvret::encode_device_time_sync(5_000_100));
            reply.extend_from_slice(&gvret::encode_device_frame(&second, 5_000_500));
            sock.write_all(&reply[..5]).unwrap();
            thread::sleep(Duration::from_millis(30));
            sock.write_all(&reply[5..]).unwrap();

            // 3. Collect client bytes until the send-frame command shows up
            //    (keepalives F1 09 are expected in between).
            let mut acc: Vec<u8> = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(4);
            let mut found = false;
            while Instant::now() < deadline && !found {
                let mut buf = [0u8; 256];
                match sock.read(&mut buf) {
                    Ok(0) => {}
                    Ok(n) => {
                        acc.extend_from_slice(&buf[..n]);
                        if acc
                            .windows(expected_on_server.len())
                            .any(|w| w == expected_on_server.as_slice())
                        {
                            found = true;
                        }
                    }
                    Err(e) if io_is_timeout(&e) => {}
                    Err(_) => break,
                }
            }
            let _ = server_tx.send(acc);
            thread::sleep(Duration::from_millis(100));
        });

        let conn = Connection::spawn(TransportKind::Tcp {
            host: "127.0.0.1".into(),
            port: addr.port(),
        });

        let events = collect_until(
            &conn.evt_rx,
            |ev| matches!(ev, ConnEvent::Frame(f) if f.id == 0x18FF_50E5),
            Duration::from_secs(5),
        );

        let mut connected = false;
        let mut device_info = None;
        let mut time_sync = None;
        let mut frames = Vec::new();
        for ev in &events {
            match ev {
                ConnEvent::Connected(_) => connected = true,
                ConnEvent::DeviceInfo(d) => device_info = Some(*d),
                ConnEvent::TimeSync { device_us } => time_sync = Some(*device_us),
                ConnEvent::Frame(f) => frames.push(*f),
                ConnEvent::Disconnected(reason) => panic!("disconnected: {reason}"),
                _ => {}
            }
        }
        assert!(connected, "no Connected event: {events:?}");
        assert_eq!(device_info.map(|d| d.build), Some(0x1234));
        assert_eq!(time_sync, Some(5_000_100));
        assert_eq!(frames.len(), 2);
        // Live timestamps are rebased to the first frame: 0 and 500 µs.
        assert_eq!(frames[0], first);
        assert_eq!(frames[1], Frame { timestamp_us: 500, ..second });

        conn.cmd_tx.send(ConnCommand::SendFrame(to_send)).unwrap();
        let acc = server_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            acc.windows(expected_cmd.len()).any(|w| w == expected_cmd),
            "send-frame command not found in {acc:02X?}"
        );

        // When the server closes its end, the client must report Disconnected
        // instead of spinning on end-of-file.
        let tail = collect_until(
            &conn.evt_rx,
            |ev| matches!(ev, ConnEvent::Disconnected(_)),
            Duration::from_secs(3),
        );
        assert!(
            tail.iter().any(|e| matches!(e, ConnEvent::Disconnected(_))),
            "expected Disconnected after peer closed the socket, got {tail:?}"
        );

        drop(conn);
        let _ = server.join();
    }

    #[test]
    fn tcp_connection_failure_reports_disconnected() {
        // Bind then drop to obtain a port that nothing is listening on.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let conn = Connection::spawn(TransportKind::Tcp {
            host: "127.0.0.1".into(),
            port,
        });
        let events = collect_until(
            &conn.evt_rx,
            |ev| matches!(ev, ConnEvent::Disconnected(_)),
            Duration::from_secs(5),
        );
        assert!(
            events.iter().any(|e| matches!(e, ConnEvent::Disconnected(_))),
            "expected Disconnected, got {events:?}"
        );
    }
}
