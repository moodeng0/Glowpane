//! LIFX bulbs and strips. How it works: https://lan.developer.lifx.com/docs/packet-contents

use std::net::{Ipv4Addr, UdpSocket};
use std::time::Duration;

use super::{Brand, Light, Question, ask, connect, tidy};
use crate::lighting::device::{Device, Kind};
use crate::lighting::effects::{Rgb, to_hsv};
use crate::lighting::stream::{self, Lights, Stream};

const PORT: u16 = 56700;
const GET_SERVICE: u16 = 2;
const STATE_SERVICE: u16 = 3;
const GET: u16 = 101;
const SET_COLOR: u16 = 102;
const STATE: u16 = 107;
const SET_POWER: u16 = 117;
const SET_ZONES: u16 = 510;
const GET_ZONES: u16 = 511;
const STATE_ZONES: u16 = 512;
/// The most lights that fit in one message.
const AT_ONCE: usize = 82;

/// Our name in the messages. Bulbs answer whoever asked, so any number but 0 and 1 will do.
const US: u32 = 0x57_4F_4C_47;

fn packet(what: u16, to_everybody: bool, data: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(36 + data.len());
    packet.extend((36 + data.len() as u16).to_le_bytes());
    packet.extend((1024u16 | 0x1000 | if to_everybody { 0x2000 } else { 0 }).to_le_bytes());
    packet.extend(US.to_le_bytes());
    packet.resize(32, 0); // whoever gets it, and no answer needed
    packet.extend(what.to_le_bytes());
    packet.extend([0; 2]);
    packet.extend(data);
    packet
}

/// The data in an answer, if it's the kind we want.
fn open(packet: &[u8], what: u16) -> Option<&[u8]> {
    let is_ours = packet.get(4..8)? == US.to_le_bytes() && packet.get(32..34)? == what.to_le_bytes();
    if is_ours { packet.get(36..) } else { None }
}

pub fn question() -> Question {
    Question { brand: Brand::Lifx, words: packet(GET_SERVICE, true, &[]), group: None, port: PORT, answer_port: 0 }
}

pub fn learn(ip: Ipv4Addr, answer: &[u8]) -> Option<Light> {
    open(answer, STATE_SERVICE)?;
    let id = answer[8..14].iter().map(|byte| format!("{byte:02x}")).collect();
    let name = ask(ip, PORT, &packet(GET, false, &[]), |answer| {
        let label = open(answer, STATE)?.get(12..44)?;
        let end = label.iter().position(|byte| *byte == 0).unwrap_or(label.len());
        Some(tidy(&String::from_utf8_lossy(&label[..end])))
    })?;
    // Bulbs with one color don't answer this.
    let zones = ask(ip, PORT, &packet(GET_ZONES, false, &[]), |answer| {
        let count = open(answer, STATE_ZONES)?.get(..2)?;
        Some(u16::from_le_bytes([count[0], count[1]]) as usize)
    });
    Some(Light {
        brand: Brand::Lifx,
        ip,
        id,
        name: if name.is_empty() { "LIFX light".into() } else { name },
        positions: stream::in_a_line(zones.unwrap_or(1).clamp(1, 1000)),
        port: PORT,
    })
}

struct Bulb {
    ip: Ipv4Addr,
    line: Option<UdpSocket>,
}

fn color_bytes(color: Rgb) -> [u8; 8] {
    let (hue, strength, brightness) = to_hsv(color);
    let whole = |amount: f64| (amount * 65535.0).round() as u16;
    let words = [whole(hue / 360.0), whole(strength), whole(brightness), 6500]; // the last is how white looks
    let mut bytes = [0; 8];
    for (place, word) in words.into_iter().enumerate() {
        bytes[place * 2..place * 2 + 2].copy_from_slice(&word.to_le_bytes());
    }
    bytes
}

fn messages(colors: &[Rgb]) -> Vec<Vec<u8>> {
    const GLIDE: u32 = 80; // milliseconds to get there, so it looks smooth
    if let [color] = colors {
        return vec![packet(SET_COLOR, false, &[&[0], &color_bytes(*color)[..], &GLIDE.to_le_bytes()].concat())];
    }
    let several = colors.chunks(AT_ONCE).enumerate().map(|(part, colors)| {
        let mut data = GLIDE.to_le_bytes().to_vec();
        data.push(1); // show it right away
        data.extend(((part * AT_ONCE) as u16).to_le_bytes());
        data.push(colors.len() as u8);
        data.extend(colors.iter().flat_map(|color| color_bytes(*color)));
        data.resize(8 + AT_ONCE * 8, 0);
        packet(SET_ZONES, false, &data)
    });
    several.collect()
}

fn set_power(on: bool) -> Vec<u8> {
    packet(SET_POWER, false, &[&(if on { 65535u16 } else { 0 }).to_le_bytes()[..], &[0; 4]].concat())
}

impl Lights for Bulb {
    const GAP: Duration = Duration::from_millis(66); // LIFX asks for no more than 20 a second
    const REPEAT: Duration = Duration::from_secs(1);
    const REPEATS: u32 = 2; // so you can still change it in LIFX's own app

    fn paint(&mut self, colors: &[Rgb]) -> bool {
        let mut words = messages(colors);
        if self.line.is_none() {
            self.line = connect(self.ip, PORT).ok();
            words.push(set_power(true)); // after the color, so the old one doesn't flash
        }
        let worked = self.line.as_ref().is_some_and(|line| words.iter().all(|message| line.send(message).is_ok()));
        if !worked {
            self.line = None;
        }
        worked
    }

    fn turn_off(&mut self) {
        if let Some(line) = self.line.take() {
            let _ = line.send(&set_power(false));
        }
    }
}

pub fn describe(light: Light, address: String) -> Device {
    let kind = if light.positions.len() > 1 { Kind::LedStrip } else { Kind::Light };
    let ip = light.ip;
    stream::describe(light.name, kind, light.positions, Stream::start(address, move || Bulb { ip, line: None }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_match_lifxs_own_example() {
        // From "Building a LIFX packet" on their site: turn every bulb green, with our own name and timing put in.
        let theirs = "31 00 00 34 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 66 00 00 00 00 55 55 FF FF FF FF AC 0D 00 04 00 00";
        let mut theirs: Vec<u8> = theirs.split(' ').map(|byte| u8::from_str_radix(byte, 16).unwrap()).collect();
        theirs[4..8].copy_from_slice(&US.to_le_bytes());
        theirs[43..45].copy_from_slice(&6500u16.to_le_bytes());
        theirs[45..49].copy_from_slice(&80u32.to_le_bytes());
        let mut ours = messages(&[Rgb::hex(0x00FF00)]).remove(0);
        assert_eq!(ours[3], 0x14);
        ours[3] = 0x34; // theirs goes to everybody
        assert_eq!(ours, theirs);
    }

    #[test]
    fn strips_get_all_their_colors() {
        let all = messages(&[Rgb::hex(0xFF0000); 90]);
        assert_eq!(all.iter().map(Vec::len).collect::<Vec<_>>(), [36 + 664; 2]);
        assert_eq!(all[0][36..52], [80, 0, 0, 0, 1, 0, 0, 82, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0x64, 0x19]);
        assert_eq!(all[1][40..44], [1, 82, 0, 8]);
    }

    #[test]
    fn odd_answers_are_ignored() {
        for length in 0..60 {
            assert_eq!(open(&vec![0xFF; length], STATE), None);
        }
        assert!(open(&packet(STATE, false, &[]), STATE).is_some_and(<[u8]>::is_empty));
    }
}
