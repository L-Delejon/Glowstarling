//! Minimal client for the OpenRGB SDK network protocol.
//!
//! Speaks protocol version 4 (negotiated down if the server is older). Only the
//! parts Glowstarling needs are implemented: device discovery, switching devices to
//! their direct/custom mode, and pushing LED colors.
//!
//! Wire format: little-endian integers; strings are a u16 length (including the
//! trailing NUL) followed by the bytes; colors are 4 bytes `[r, g, b, 0]`.

use std::fmt;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

pub const DEFAULT_PORT: u16 = 6742;
/// Highest protocol version this client understands.
pub const CLIENT_PROTOCOL_VERSION: u32 = 4;

const MAGIC: &[u8; 4] = b"ORGB";
const HEADER_LEN: usize = 16;
const MAX_PACKET_SIZE: u32 = 8 * 1024 * 1024;

mod packet {
    pub const REQUEST_CONTROLLER_COUNT: u32 = 0;
    pub const REQUEST_CONTROLLER_DATA: u32 = 1;
    pub const REQUEST_PROTOCOL_VERSION: u32 = 40;
    pub const SET_CLIENT_NAME: u32 = 50;
    pub const DEVICE_LIST_UPDATED: u32 = 100;
    pub const RESIZE_ZONE: u32 = 1000;
    pub const UPDATE_LEDS: u32 = 1050;
    pub const UPDATE_ZONE_LEDS: u32 = 1051;
    pub const SET_CUSTOM_MODE: u32 = 1100;
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Protocol(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "connection error: {e}"),
            Error::Protocol(m) => write!(f, "OpenRGB protocol error: {m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const BLACK: Color = Color { r: 0, g: 0, b: 0 };

    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b }
    }
}

#[derive(Debug, Clone)]
pub struct Mode {
    pub name: String,
    pub value: i32,
    pub flags: u32,
    pub color_mode: u32,
}

#[derive(Debug, Clone)]
pub struct Matrix {
    pub height: u32,
    pub width: u32,
    /// Row-major; each entry is a zone-relative LED index, or `u32::MAX` for "no LED".
    pub map: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct Zone {
    pub name: String,
    pub zone_type: i32,
    pub leds_min: u32,
    pub leds_max: u32,
    pub leds_count: u32,
    /// Index of this zone's first LED in the controller's LED list.
    pub start_index: u32,
    pub matrix: Option<Matrix>,
}

impl Zone {
    pub fn is_matrix(&self) -> bool {
        self.matrix.is_some()
    }
}

#[derive(Debug, Clone)]
pub struct Led {
    pub name: String,
    pub value: u32,
}

#[derive(Debug, Clone)]
pub struct Controller {
    /// Index on the server; only valid until the device list changes.
    pub index: u32,
    pub device_type: i32,
    pub name: String,
    pub vendor: String,
    pub description: String,
    pub version: String,
    pub serial: String,
    pub location: String,
    pub modes: Vec<Mode>,
    pub active_mode: i32,
    pub zones: Vec<Zone>,
    pub leds: Vec<Led>,
    pub colors: Vec<Color>,
}

impl Controller {
    pub fn type_name(&self) -> &'static str {
        device_type_name(self.device_type)
    }
}

pub fn device_type_name(t: i32) -> &'static str {
    match t {
        0 => "motherboard",
        1 => "ram",
        2 => "gpu",
        3 => "cooler",
        4 => "led strip",
        5 => "keyboard",
        6 => "mouse",
        7 => "mousemat",
        8 => "headset",
        9 => "headset stand",
        10 => "gamepad",
        11 => "light",
        12 => "speaker",
        13 => "virtual",
        14 => "storage",
        15 => "case",
        16 => "microphone",
        17 => "accessory",
        18 => "keypad",
        _ => "other",
    }
}

pub struct Client {
    stream: TcpStream,
    protocol: u32,
    rx: Vec<u8>,
    tx: Vec<u8>,
    device_list_changed: bool,
}

impl Client {
    /// Connects, negotiates the protocol version and registers `client_name`.
    pub fn connect(addr: impl ToSocketAddrs, client_name: &str) -> Result<Client> {
        let mut last_err = None;
        let mut stream = None;
        for a in addr.to_socket_addrs()? {
            match TcpStream::connect_timeout(&a, Duration::from_secs(2)) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        let stream = match stream {
            Some(s) => s,
            None => {
                return Err(Error::Io(last_err.unwrap_or_else(|| {
                    io::Error::new(ErrorKind::NotFound, "address did not resolve")
                })));
            }
        };
        stream.set_nodelay(true)?;
        // A server that stops reading must not block us forever.
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;

        let mut client = Client {
            stream,
            protocol: 0,
            rx: Vec::with_capacity(4096),
            tx: Vec::with_capacity(4096),
            device_list_changed: false,
        };

        // Servers that predate protocol 1 never answer this request.
        client.stream.set_read_timeout(Some(Duration::from_secs(1)))?;
        client.send(0, packet::REQUEST_PROTOCOL_VERSION, &CLIENT_PROTOCOL_VERSION.to_le_bytes())?;
        let server_version = match client.read_packet(packet::REQUEST_PROTOCOL_VERSION) {
            Ok(body) => Reader::new(&body).u32()?,
            Err(Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => 0,
            Err(e) => return Err(e),
        };
        client.protocol = server_version.min(CLIENT_PROTOCOL_VERSION);
        client.stream.set_read_timeout(Some(Duration::from_secs(10)))?;

        let mut name = client_name.as_bytes().to_vec();
        name.push(0);
        client.send(0, packet::SET_CLIENT_NAME, &name)?;
        Ok(client)
    }

    /// Protocol version agreed with the server.
    pub fn protocol(&self) -> u32 {
        self.protocol
    }

    pub fn controller_count(&mut self) -> Result<u32> {
        self.send(0, packet::REQUEST_CONTROLLER_COUNT, &[])?;
        let body = self.read_packet(packet::REQUEST_CONTROLLER_COUNT)?;
        Reader::new(&body).u32()
    }

    pub fn controller(&mut self, index: u32) -> Result<Controller> {
        let version = self.protocol;
        if version >= 1 {
            self.send(index, packet::REQUEST_CONTROLLER_DATA, &version.to_le_bytes())?;
        } else {
            self.send(index, packet::REQUEST_CONTROLLER_DATA, &[])?;
        }
        let body = self.read_packet(packet::REQUEST_CONTROLLER_DATA)?;
        parse_controller(&body, index, version)
    }

    pub fn controllers(&mut self) -> Result<Vec<Controller>> {
        let count = self.controller_count()?;
        (0..count).map(|i| self.controller(i)).collect()
    }

    /// Sets how many LEDs a resizable zone has (an ARGB header or fan port, for example).
    /// OpenRGB announces a device list change afterwards; read the controller again.
    pub fn resize_zone(&mut self, index: u32, zone: u32, size: u32) -> Result<()> {
        let mut body = [0u8; 8];
        body[..4].copy_from_slice(&zone.to_le_bytes());
        body[4..].copy_from_slice(&size.to_le_bytes());
        self.send(index, packet::RESIZE_ZONE, &body)
    }

    /// Switches a device to its software-controlled ("Direct"/custom) mode.
    pub fn set_custom_mode(&mut self, index: u32) -> Result<()> {
        self.send(index, packet::SET_CUSTOM_MODE, &[])
    }

    /// Sets every LED of a controller in one packet.
    pub fn update_leds(&mut self, index: u32, colors: &[Color]) -> Result<()> {
        let n = colors_len(colors)?;
        let size = 4 + 2 + 4 * n as u32;
        self.send_with(index, packet::UPDATE_LEDS, size, |buf| {
            buf.extend_from_slice(&size.to_le_bytes());
            buf.extend_from_slice(&n.to_le_bytes());
            push_colors(buf, colors);
        })
    }

    /// Sets the LEDs of one zone.
    pub fn update_zone_leds(&mut self, index: u32, zone: u32, colors: &[Color]) -> Result<()> {
        let n = colors_len(colors)?;
        let size = 4 + 4 + 2 + 4 * n as u32;
        self.send_with(index, packet::UPDATE_ZONE_LEDS, size, |buf| {
            buf.extend_from_slice(&size.to_le_bytes());
            buf.extend_from_slice(&zone.to_le_bytes());
            buf.extend_from_slice(&n.to_le_bytes());
            push_colors(buf, colors);
        })
    }

    /// Reads any packets the server sent on its own, without blocking.
    /// Returns `true` once if the server reported that its device list changed.
    pub fn poll_device_list_changed(&mut self) -> Result<bool> {
        self.stream.set_nonblocking(true)?;
        let mut chunk = [0u8; 4096];
        let res = loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => break Err(Error::Io(io::Error::new(ErrorKind::ConnectionAborted, "server closed the connection"))),
                Ok(n) => self.rx.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break Ok(()),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => break Err(Error::Io(e)),
            }
        };
        self.stream.set_nonblocking(false)?;
        res?;
        while let Some((_, id, _body)) = self.take_packet()? {
            if id == packet::DEVICE_LIST_UPDATED {
                self.device_list_changed = true;
            }
        }
        Ok(std::mem::take(&mut self.device_list_changed))
    }

    fn send(&mut self, dev: u32, id: u32, body: &[u8]) -> Result<()> {
        self.send_with(dev, id, body.len() as u32, |buf| buf.extend_from_slice(body))
    }

    fn send_with(&mut self, dev: u32, id: u32, size: u32, fill: impl FnOnce(&mut Vec<u8>)) -> Result<()> {
        self.tx.clear();
        self.tx.extend_from_slice(MAGIC);
        self.tx.extend_from_slice(&dev.to_le_bytes());
        self.tx.extend_from_slice(&id.to_le_bytes());
        self.tx.extend_from_slice(&size.to_le_bytes());
        fill(&mut self.tx);
        debug_assert_eq!(self.tx.len(), HEADER_LEN + size as usize);
        self.stream.write_all(&self.tx)?;
        Ok(())
    }

    /// Blocks until a packet with `want` arrives; other packets are handled or dropped.
    fn read_packet(&mut self, want: u32) -> Result<Vec<u8>> {
        let mut chunk = [0u8; 8192];
        loop {
            while let Some((_, id, body)) = self.take_packet()? {
                if id == want {
                    return Ok(body);
                }
                if id == packet::DEVICE_LIST_UPDATED {
                    self.device_list_changed = true;
                }
            }
            let n = self.stream.read(&mut chunk)?;
            if n == 0 {
                return Err(Error::Io(io::Error::new(ErrorKind::ConnectionAborted, "server closed the connection")));
            }
            self.rx.extend_from_slice(&chunk[..n]);
        }
    }

    /// Removes one complete packet from the receive buffer, if there is one.
    fn take_packet(&mut self) -> Result<Option<(u32, u32, Vec<u8>)>> {
        if self.rx.len() < HEADER_LEN {
            return Ok(None);
        }
        if &self.rx[0..4] != MAGIC {
            return Err(Error::Protocol("packet did not start with ORGB".into()));
        }
        let mut r = Reader::new(&self.rx[4..HEADER_LEN]);
        let dev = r.u32()?;
        let id = r.u32()?;
        let size = r.u32()?;
        if size > MAX_PACKET_SIZE {
            return Err(Error::Protocol(format!("packet of {size} bytes exceeds the 8 MiB limit")));
        }
        let total = HEADER_LEN + size as usize;
        if self.rx.len() < total {
            return Ok(None);
        }
        let body = self.rx[HEADER_LEN..total].to_vec();
        self.rx.drain(..total);
        Ok(Some((dev, id, body)))
    }
}

fn colors_len(colors: &[Color]) -> Result<u16> {
    u16::try_from(colors.len()).map_err(|_| Error::Protocol("too many LEDs in one update".into()))
}

fn push_colors(buf: &mut Vec<u8>, colors: &[Color]) {
    buf.reserve(colors.len() * 4);
    for c in colors {
        buf.extend_from_slice(&[c.r, c.g, c.b, 0]);
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Reader { buf, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.buf.len())
            .ok_or_else(|| Error::Protocol(format!("controller data ended early (wanted {n} bytes at offset {})", self.pos)))?;
        let s = &self.buf[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn string(&mut self) -> Result<String> {
        let len = self.u16()? as usize;
        let bytes = self.take(len)?;
        let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }

    fn color(&mut self) -> Result<Color> {
        let b = self.take(4)?;
        Ok(Color::new(b[0], b[1], b[2]))
    }

    fn colors(&mut self) -> Result<Vec<Color>> {
        let n = self.u16()? as usize;
        (0..n).map(|_| self.color()).collect()
    }
}

fn parse_controller(body: &[u8], index: u32, v: u32) -> Result<Controller> {
    let mut r = Reader::new(body);
    let _data_size = r.u32()?;
    let device_type = r.i32()?;
    let name = r.string()?;
    let vendor = if v >= 1 { r.string()? } else { String::new() };
    let description = r.string()?;
    let version = r.string()?;
    let serial = r.string()?;
    let location = r.string()?;

    let num_modes = r.u16()?;
    let active_mode = r.i32()?;
    let mut modes = Vec::with_capacity(num_modes as usize);
    for _ in 0..num_modes {
        let name = r.string()?;
        let value = r.i32()?;
        let flags = r.u32()?;
        let _speed_min = r.u32()?;
        let _speed_max = r.u32()?;
        if v >= 3 {
            let _brightness_min = r.u32()?;
            let _brightness_max = r.u32()?;
        }
        let _colors_min = r.u32()?;
        let _colors_max = r.u32()?;
        let _speed = r.u32()?;
        if v >= 3 {
            let _brightness = r.u32()?;
        }
        let _direction = r.u32()?;
        let color_mode = r.u32()?;
        let _mode_colors = r.colors()?;
        modes.push(Mode { name, value, flags, color_mode });
    }

    let num_zones = r.u16()?;
    let mut zones = Vec::with_capacity(num_zones as usize);
    let mut start_index = 0u32;
    for _ in 0..num_zones {
        let name = r.string()?;
        let zone_type = r.i32()?;
        let leds_min = r.u32()?;
        let leds_max = r.u32()?;
        let leds_count = r.u32()?;
        let matrix_len = r.u16()?;
        let matrix = if matrix_len > 0 {
            let height = r.u32()?;
            let width = r.u32()?;
            let cells = (height as usize)
                .checked_mul(width as usize)
                .filter(|&c| c * 4 + 8 <= matrix_len as usize)
                .ok_or_else(|| Error::Protocol(format!("zone {name:?} has an inconsistent matrix map")))?;
            let map = (0..cells).map(|_| r.u32()).collect::<Result<Vec<_>>>()?;
            // Skip any trailing bytes the server counted in matrix_len.
            r.take(matrix_len as usize - 8 - cells * 4)?;
            Some(Matrix { height, width, map })
        } else {
            None
        };
        if v >= 4 {
            let num_segments = r.u16()?;
            for _ in 0..num_segments {
                let _name = r.string()?;
                let _type = r.i32()?;
                let _start = r.u32()?;
                let _count = r.u32()?;
            }
        }
        zones.push(Zone { name, zone_type, leds_min, leds_max, leds_count, start_index, matrix });
        start_index = start_index.saturating_add(leds_count);
    }

    let num_leds = r.u16()?;
    let mut leds = Vec::with_capacity(num_leds as usize);
    for _ in 0..num_leds {
        let name = r.string()?;
        let value = r.u32()?;
        leds.push(Led { name, value });
    }
    let colors = r.colors()?;

    Ok(Controller {
        index,
        device_type,
        name,
        vendor,
        description,
        version,
        serial,
        location,
        modes,
        active_mode,
        zones,
        leds,
        colors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(buf: &mut Vec<u8>, v: &str) {
        buf.extend_from_slice(&((v.len() + 1) as u16).to_le_bytes());
        buf.extend_from_slice(v.as_bytes());
        buf.push(0);
    }

    #[test]
    fn parses_v4_controller_with_matrix_zone() {
        let mut b = Vec::new();
        b.extend_from_slice(&0u32.to_le_bytes()); // data_size (ignored)
        b.extend_from_slice(&5i32.to_le_bytes()); // keyboard
        for v in ["Board", "Vendor", "Desc", "1.0", "SN", "HID"] {
            s(&mut b, v);
        }
        b.extend_from_slice(&1u16.to_le_bytes()); // modes
        b.extend_from_slice(&0i32.to_le_bytes()); // active
        s(&mut b, "Direct");
        b.extend_from_slice(&7i32.to_le_bytes()); // value
        for x in [32u32, 0, 0, 0, 100, 0, 0, 0, 100, 0, 1] {
            b.extend_from_slice(&x.to_le_bytes());
        }
        b.extend_from_slice(&0u16.to_le_bytes()); // mode colors

        b.extend_from_slice(&1u16.to_le_bytes()); // zones
        s(&mut b, "Keys");
        b.extend_from_slice(&1i32.to_le_bytes());
        for x in [3u32, 3, 3] {
            b.extend_from_slice(&x.to_le_bytes());
        }
        b.extend_from_slice(&(8u16 + 4 * 4).to_le_bytes()); // matrix_len
        b.extend_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(&2u32.to_le_bytes());
        for x in [0u32, 1, u32::MAX, 2] {
            b.extend_from_slice(&x.to_le_bytes());
        }
        b.extend_from_slice(&0u16.to_le_bytes()); // segments

        b.extend_from_slice(&3u16.to_le_bytes()); // leds
        for n in ["A", "B", "C"] {
            s(&mut b, n);
            b.extend_from_slice(&0u32.to_le_bytes());
        }
        b.extend_from_slice(&3u16.to_le_bytes()); // colors
        b.extend_from_slice(&[1, 2, 3, 0, 4, 5, 6, 0, 7, 8, 9, 0]);

        let c = parse_controller(&b, 0, 4).unwrap();
        assert_eq!(c.name, "Board");
        assert_eq!(c.vendor, "Vendor");
        assert_eq!(c.type_name(), "keyboard");
        assert_eq!(c.modes[0].name, "Direct");
        assert_eq!(c.modes[0].value, 7);
        let m = c.zones[0].matrix.as_ref().unwrap();
        assert_eq!((m.width, m.height), (2, 2));
        assert_eq!(m.map[2], u32::MAX);
        assert_eq!(c.leds.len(), 3);
        assert_eq!(c.colors[2], Color::new(7, 8, 9));
    }

    #[test]
    fn truncated_data_is_an_error_not_a_panic() {
        assert!(parse_controller(&[0, 0, 0, 0, 5], 0, 4).is_err());
    }
}
