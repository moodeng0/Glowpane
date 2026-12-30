//! Govee strips and lamps. They only listen once "LAN Control" is switched on in the Govee Home app.
//! How it works: https://app-h5.govee.com/user-manual/wlan-guide. Colors for each part of a strip aren't in that
//! guide, so that comes from OpenRGB.

use std::net::{Ipv4Addr, UdpSocket};
use std::time::Duration;

use serde_json::{Value, json};

use super::{Brand, Light, Question, connect, tidy};
use crate::lighting::device::{Device, Kind};
use crate::lighting::effects::Rgb;
use crate::lighting::stream::{self, Lights, Stream};

/// Models that can show several colors at once, and how many. OpenRGB knows these too.
const PARTS: [(&str, usize); 5] = [("H612F", 12), ("H619A", 20), ("H70B1", 20), ("H6046", 20), ("H607C", 174)];

fn command(what: &str, data: Value) -> Vec<u8> {
    json!({ "msg": { "cmd": what, "data": data } }).to_string().into_bytes()
}

pub fn question() -> Question {
    let words = command("scan", json!({ "account_topic": "reserve" }));
    // Their answers always come to port 4002.
    Question { brand: Brand::Govee, words, group: Some(Ipv4Addr::new(239, 255, 255, 250)), port: 4001, answer_port: 4002 }
}

pub fn learn(ip: Ipv4Addr, answer: &[u8]) -> Option<Light> {
    let answer: Value = serde_json::from_slice(answer.trim_ascii_end().strip_suffix(b"\0").unwrap_or(answer)).ok()?;
    let data = &answer["msg"]["data"];
    let model = tidy(data["sku"].as_str().filter(|_| answer["msg"]["cmd"] == "scan")?);
    let parts = PARTS.iter().find(|(own, _)| *own == model).map_or(1, |(_, parts)| *parts);
    Some(Light {
        brand: Brand::Govee,
        ip,
        id: data["device"].as_str().filter(|id| !id.is_empty()).map_or(ip.to_string(), tidy),
        name: format!("Govee {model}"),
        positions: stream::in_a_line(parts),
        port: 4003,
    })
}

struct Lamp {
    ip: Ipv4Addr,
    port: u16,
    line: Option<UdpSocket>,
}

fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for three in data.chunks(3) {
        let bits = three.iter().chain(&[0, 0]).take(3).fold(0, |bits: u32, byte| bits << 8 | *byte as u32);
        for place in 0..4 {
            text.push(if place <= three.len() { LETTERS[(bits >> (18 - place * 6)) as usize & 63] as char } else { '=' });
        }
    }
    text
}

/// A message in the format for colors in parts: BB, how long, what to do, the data and a check byte.
fn in_parts(what: u8, data: &[u8]) -> Vec<u8> {
    let [high, low] = (data.len() as u16).to_be_bytes();
    let mut message = [&[0xBB, high, low, what], data].concat();
    message.push(message.iter().fold(0, |check, byte| check ^ byte));
    command("razer", json!({ "pt": base64(&message) }))
}

fn colors_message(colors: &[Rgb]) -> Vec<u8> {
    if let [c] = colors {
        return command("colorwc", json!({ "color": { "r": c.r, "g": c.g, "b": c.b }, "colorTemInKelvin": 0 }));
    }
    let colors = &colors[..colors.len().min(255)];
    let mut data = vec![1, colors.len() as u8]; // 1 = don't blend them into each other
    data.extend(colors.iter().flat_map(|c| [c.r, c.g, c.b]));
    in_parts(0xB0, &data)
}

/// Switches colors in parts on or off.
fn use_parts(on: bool) -> Vec<u8> {
    in_parts(0xB1, &[on as u8])
}

impl Lamp {
    fn say(&self, messages: &[Vec<u8>]) -> bool {
        self.line.as_ref().is_some_and(|line| messages.iter().all(|message| line.send(message).is_ok()))
    }
}

impl Lights for Lamp {
    const GAP: Duration = Duration::from_millis(100);
    const REPEAT: Duration = Duration::from_secs(10);
    const REPEATS: u32 = 2; // so you can still change it in Govee's own app

    fn paint(&mut self, colors: &[Rgb]) -> bool {
        if self.line.is_none() {
            self.line = connect(self.ip, self.port).ok();
            let mut start = vec![command("turn", json!({ "value": 1 })), command("brightness", json!({ "value": 100 }))];
            if colors.len() > 1 {
                start.push(use_parts(true));
            }
            self.say(&start);
        }
        let worked = self.say(&[colors_message(colors)]);
        if !worked {
            self.line = None;
        }
        worked
    }

    fn turn_off(&mut self) {
        self.say(&[use_parts(false), command("turn", json!({ "value": 0 }))]);
        self.line = None; // so it's switched on again next time
    }
}

pub fn describe(light: Light, address: String) -> Device {
    let Light { ip, port, name, positions, .. } = light;
    stream::describe(name, Kind::LedStrip, positions, Stream::start(address, move || Lamp { ip, port, line: None }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_match_govees_guide_and_openrgb() {
        let text = |message: Vec<u8>| String::from_utf8(message).unwrap();
        let red: Value = serde_json::from_slice(&colors_message(&[Rgb::hex(0xFF0010)])).unwrap();
        assert_eq!(red, json!({ "msg": { "cmd": "colorwc", "data": { "color": { "r": 255, "g": 0, "b": 16 }, "colorTemInKelvin": 0 } } }));
        // OpenRGB has these two written out in full: BB 00 01 B1 01 0A and BB 00 01 B1 00 0B.
        assert!(text(use_parts(true)).contains(&format!("\"{}\"", base64(&[0xBB, 0, 1, 0xB1, 1, 0x0A]))));
        assert!(text(use_parts(false)).contains(&format!("\"{}\"", base64(&[0xBB, 0, 1, 0xB1, 0, 0x0B]))));
        let two = [0xBB, 0, 8, 0xB0, 1, 2, 1, 2, 3, 4, 5, 6, 0xBB ^ 8 ^ 0xB0 ^ 1 ^ 2 ^ 1 ^ 2 ^ 3 ^ 4 ^ 5 ^ 6];
        assert!(text(colors_message(&[Rgb::hex(0x010203), Rgb::hex(0x040506)])).contains(&format!("\"{}\"", base64(&two))));
    }

    #[test]
    fn base64_is_the_usual_one() {
        for (data, text) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(data.as_bytes()), text);
        }
    }

    #[test]
    fn only_scan_answers_make_a_light() {
        let ip = Ipv4Addr::new(192, 168, 1, 23);
        let light = learn(ip, br#"{"msg":{"cmd":"scan","data":{"ip":"192.168.1.23","device":"1F:80:C5:32:32:36:72:4E","sku":"H619A"}}}"#).unwrap();
        assert_eq!((light.name.as_str(), light.id.as_str(), light.positions.len()), ("Govee H619A", "1F:80:C5:32:32:36:72:4E", 20));
        assert_eq!(learn(ip, br#"{"msg":{"cmd":"scan","data":{"sku":"H6159"}}}"#).unwrap().positions.len(), 1);
        for odd in [&b"{}"[..], b"", b"\xFF\0", br#"{"msg":{"cmd":"devStatus","data":{"sku":"H6159"}}}"#] {
            assert_eq!(learn(ip, odd), None);
        }
    }
}
