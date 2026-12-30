//! Talks to the lights. It sends messages to OpenRGB, which runs in the background on this PC only
//! (address 127.0.0.1, port 6742).

use std::io::{self, Error, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use super::device::{Device, Kind, Mode, Zone};
use super::effects::Rgb;

const GET_DEVICE_COUNT: u32 = 0;
const GET_DEVICE: u32 = 1;
const SET_PROTOCOL: u32 = 40;
const SET_APP_NAME: u32 = 50;
const DEVICE_LIST_UPDATED: u32 = 100;
const RESIZE_ZONE: u32 = 1000;
const SET_COLORS: u32 = 1050;
const USE_CUSTOM_MODE: u32 = 1100;
const SET_MODE: u32 = 1101;
const PROTOCOL_VERSION: u32 = 3;

const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

pub struct Client {
    connection: TcpStream,
    replies: Receiver<(u32, Vec<u8>)>,
    flags: Arc<Flags>,
}

#[derive(Default)]
struct Flags {
    /// Something was plugged in or unplugged.
    list_changed: AtomicBool,
    closed: AtomicBool,
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.connection.shutdown(Shutdown::Both); // this also ends the listening thread
    }
}

impl Client {
    pub fn connect(port: u16) -> io::Result<Client> {
        let connection = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), REPLY_TIMEOUT)?;
        connection.set_nodelay(true)?;
        connection.set_write_timeout(Some(REPLY_TIMEOUT))?;

        let (sender, replies) = channel();
        let flags = Arc::new(Flags::default());
        let (listening, shared) = (connection.try_clone()?, flags.clone());
        std::thread::Builder::new().name("listen".into()).stack_size(256 * 1024).spawn(move || {
            let _ = listen(listening, sender, &shared);
            shared.closed.store(true, Relaxed);
        })?;

        let mut client = Client { connection, replies, flags };
        client.ask(0, SET_PROTOCOL, &PROTOCOL_VERSION.to_le_bytes())?;
        client.send(0, SET_APP_NAME, b"Glowpane\0")?;
        Ok(client)
    }

    /// Asks for every device that was found, whatever the brand.
    pub fn devices(&mut self) -> io::Result<Vec<Device>> {
        let count = Reader(&self.ask(0, GET_DEVICE_COUNT, &[])?).u32()?;
        (0..count).map(|i| read_device(i, &self.ask(i, GET_DEVICE, &PROTOCOL_VERSION.to_le_bytes())?)).collect()
    }

    /// Switches a device to the mode where we choose the colors.
    pub fn use_custom_colors(&mut self, device: &Device) -> io::Result<()> {
        self.send(device.index, USE_CUSTOM_MODE, &[])
    }

    /// Sends one color per light.
    pub fn set_colors(&mut self, device: &Device, colors: &[Rgb]) -> io::Result<()> {
        let mut data = Vec::with_capacity(6 + colors.len() * 4);
        data.extend((6 + colors.len() as u32 * 4).to_le_bytes());
        write_colors(&mut data, colors);
        self.send(device.index, SET_COLORS, &data)
    }

    /// Starts one of the device's own built-in modes.
    pub fn set_mode(&mut self, device: &Device, mode: &Mode) -> io::Result<()> {
        self.send(device.index, SET_MODE, &mode_message(mode))
    }

    /// Tells a fan header how many lights are plugged into it. OpenRGB remembers this.
    pub fn set_light_count(&mut self, device: &Device, zone: i32, count: i32) -> io::Result<()> {
        self.send(device.index, RESIZE_ZONE, &[zone.to_le_bytes(), count.to_le_bytes()].concat())
    }

    /// True once after something was plugged in or unplugged.
    pub fn take_list_changed(&self) -> bool {
        self.flags.list_changed.swap(false, Relaxed)
    }

    pub fn check_open(&self) -> io::Result<()> {
        if self.flags.closed.load(Relaxed) { Err(closed()) } else { Ok(()) }
    }

    // ---- Messages. Each starts with 16 bytes: "ORGB", device number, message type, size. ----

    fn send(&mut self, device: u32, kind: u32, data: &[u8]) -> io::Result<()> {
        let mut message = Vec::with_capacity(16 + data.len());
        message.extend(b"ORGB");
        message.extend(device.to_le_bytes());
        message.extend(kind.to_le_bytes());
        message.extend((data.len() as u32).to_le_bytes());
        message.extend(data);
        self.connection.write_all(&message)
    }

    fn ask(&mut self, device: u32, kind: u32, data: &[u8]) -> io::Result<Vec<u8>> {
        while self.replies.try_recv().is_ok() {} // a late answer to an older question
        self.send(device, kind, data)?;
        let deadline = Instant::now() + REPLY_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.replies.recv_timeout(left) {
                Ok((answered, data)) if answered == kind => return Ok(data),
                Ok(_) => {}
                Err(_) => {
                    self.check_open()?;
                    return Err(Error::new(ErrorKind::TimedOut, "OpenRGB didn't answer."));
                }
            }
        }
    }
}

fn closed() -> Error {
    Error::new(ErrorKind::ConnectionAborted, "The connection to OpenRGB closed.")
}

// Reads everything OpenRGB sends, for as long as we're connected.
fn listen(mut connection: TcpStream, replies: Sender<(u32, Vec<u8>)>, flags: &Flags) -> io::Result<()> {
    let mut header = [0; 16];
    loop {
        connection.read_exact(&mut header)?;
        let mut rest = Reader(&header[4..]);
        let (_device, kind, size) = (rest.u32()?, rest.u32()?, rest.u32()?);
        if !header.starts_with(b"ORGB") || size > 16_000_000 {
            return Err(Error::new(ErrorKind::InvalidData, "Got a message that isn't from OpenRGB."));
        }
        let mut data = vec![0; size as usize];
        connection.read_exact(&mut data)?;
        if kind == DEVICE_LIST_UPDATED {
            flags.list_changed.store(true, Relaxed);
        } else if replies.send((kind, data)).is_err() {
            return Ok(());
        }
    }
}

fn write_colors(data: &mut Vec<u8>, colors: &[Rgb]) {
    data.extend((colors.len() as u16).to_le_bytes());
    for c in colors {
        data.extend([c.r, c.g, c.b, 0]);
    }
}

fn mode_message(mode: &Mode) -> Vec<u8> {
    let mut data = vec![0; 4]; // total size, filled in at the end
    data.extend(mode.index.to_le_bytes());
    data.extend((mode.name.len() as u16 + 1).to_le_bytes());
    data.extend(mode.name.as_bytes());
    data.push(0);
    data.extend(mode.value.to_le_bytes());
    for value in [
        mode.flags,
        mode.speed_min,
        mode.speed_max,
        mode.brightness_min,
        mode.brightness_max,
        mode.colors_min,
        mode.colors_max,
        mode.speed,
        mode.brightness,
        mode.direction,
        mode.color_mode,
    ] {
        data.extend(value.to_le_bytes());
    }
    write_colors(&mut data, &mode.colors);
    let size = data.len() as u32;
    data[..4].copy_from_slice(&size.to_le_bytes());
    data
}

// ---- Reading a device. The fields must be read in the exact order OpenRGB sends them. ----

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> io::Result<&'a [u8]> {
        let (now, later) = self.0.split_at_checked(count).ok_or(Error::new(ErrorKind::UnexpectedEof, "That message was cut short."))?;
        self.0 = later;
        Ok(now)
    }
    fn u16(&mut self) -> io::Result<usize> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]) as usize)
    }
    fn u32(&mut self) -> io::Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn i32(&mut self) -> io::Result<i32> {
        Ok(self.u32()? as i32)
    }
    fn text(&mut self) -> io::Result<String> {
        let length = self.u16()?;
        Ok(String::from_utf8_lossy(self.take(length)?).trim_end_matches('\0').to_string())
    }
    fn colors(&mut self) -> io::Result<Vec<Rgb>> {
        let count = self.u16()?;
        Ok(self.take(count * 4)?.chunks(4).map(|c| Rgb { r: c[0], g: c[1], b: c[2] }).collect())
    }
}

fn read_device(index: u32, data: &[u8]) -> io::Result<Device> {
    let mut from = Reader(data);
    from.u32()?; // total size
    let kind = Kind::from_number(from.i32()?);
    let name = from.text()?;
    for _ in 0..4 {
        from.text()?; // brand, description, version, serial
    }
    let location = from.text()?;

    let mode_count = from.u16()?;
    let active_mode = from.i32()?;
    let modes = (0..mode_count as i32).map(|i| read_mode(&mut from, i)).collect::<io::Result<_>>()?;

    let zone_count = from.u16()?;
    let mut positions = Vec::new();
    let zones = (0..zone_count as i32).map(|i| read_zone(&mut from, i, &mut positions)).collect::<io::Result<_>>()?;

    let lights = from.u16()?;
    for _ in 0..lights {
        from.text()?;
        from.u32()?;
    }
    let colors = from.colors()?;

    // The two counts should match. If they ever don't, trust the list of lights.
    positions.resize(lights, (0.5, 0.5));
    Ok(Device {
        index,
        key: name.clone(),
        name,
        location,
        kind,
        modes,
        zones,
        positions,
        active_mode,
        first_color: colors.first().copied().unwrap_or(Rgb::BLACK),
        state: Default::default(),
        direct: None,
    })
}

fn read_mode(from: &mut Reader, index: i32) -> io::Result<Mode> {
    Ok(Mode {
        index,
        name: from.text()?,
        value: from.i32()?,
        flags: from.u32()?,
        speed_min: from.u32()?,
        speed_max: from.u32()?,
        brightness_min: from.u32()?,
        brightness_max: from.u32()?,
        colors_min: from.u32()?,
        colors_max: from.u32()?,
        speed: from.u32()?,
        brightness: from.u32()?,
        direction: from.u32()?,
        color_mode: from.u32()?,
        colors: from.colors()?,
    })
}

fn read_zone(from: &mut Reader, index: i32, positions: &mut Vec<(f64, f64)>) -> io::Result<Zone> {
    let name = from.text()?;
    from.u32()?; // zone type
    let (min, max, light_count) = (from.i32()?, from.i32()?, from.i32()?);
    if !(0..=65535).contains(&light_count) {
        return Err(Error::new(ErrorKind::InvalidData, "That isn't a real number of lights."));
    }

    // Start with the lights in a straight line.
    let count = light_count as usize;
    let mut places: Vec<_> = (0..count).map(|i| ((i as f64 + 0.5) / count as f64, 0.5)).collect();

    // Keyboards also send a grid showing where each key is.
    if from.u16()? > 0 {
        let (rows, columns) = (from.u32()?, from.u32()?);
        for row in 0..rows {
            for column in 0..columns {
                if let Some(place) = places.get_mut(from.u32()? as usize) {
                    *place = ((column as f64 + 0.5) / columns as f64, (row as f64 + 0.5) / rows as f64);
                }
            }
        }
    }
    positions.extend(places);
    Ok(Zone { index, name, light_count, min, max })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_reads_back_the_same_as_it_was_written() {
        let mode = Mode {
            index: 3,
            name: "Breathing".into(),
            value: 7,
            flags: 0x51,
            speed_min: 9,
            speed_max: 1,
            colors_min: 1,
            colors_max: 7,
            speed: 5,
            brightness: 80,
            color_mode: 2,
            colors: vec![Rgb::hex(0x00FF7C), Rgb::hex(0x123456)],
            ..Default::default()
        };
        let data = mode_message(&mode);
        let mut from = Reader(&data);
        assert_eq!(from.u32().unwrap() as usize, data.len());
        assert_eq!(from.i32().unwrap(), 3);
        assert_eq!(read_mode(&mut from, 3).unwrap(), mode);
        assert!(from.0.is_empty());
    }

    #[test]
    fn a_broken_message_is_an_error_and_not_a_crash() {
        for length in 0..40 {
            assert!(read_device(0, &vec![0xFF; length]).is_err());
        }
    }
}
