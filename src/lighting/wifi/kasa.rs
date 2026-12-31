//! TP-Link Kasa bulbs and strips. The messages come from python-kasa and OpenRGB. The whole light is one color.
//! Tapo and the newest Kasa lights need your TP-Link password, so those aren't here.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

use serde_json::{Value, json};

use super::{Brand, Light, PATIENCE, Question, tidy};
use crate::lighting::device::{Device, Kind};
use crate::lighting::effects::{Rgb, to_hsv};
use crate::lighting::stream::{self, Lights, Stream};

const PORT: u16 = 9999;

/// They scramble every message: each byte is mixed with the scrambled one before it.
fn scramble(words: &[u8]) -> Vec<u8> {
    let mix = |last: &mut u8, byte: &u8| {
        *last ^= byte;
        Some(*last)
    };
    words.iter().scan(171, mix).collect()
}

fn unscramble(words: &[u8]) -> Vec<u8> {
    words.iter().scan(171, |last, byte| Some(std::mem::replace(last, *byte) ^ byte)).collect()
}

pub fn question() -> Question {
    Question { brand: Brand::Kasa, words: scramble(br#"{"system":{"get_sysinfo":{}}}"#), group: None, port: PORT, answer_port: 0 }
}

pub fn learn(ip: Ipv4Addr, answer: &[u8]) -> Option<Light> {
    let answer: Value = serde_json::from_slice(&unscramble(answer)).ok()?;
    let info = &answer["system"]["get_sysinfo"];
    if info["is_color"] != 1 {
        return None; // a plug, or a white bulb
    }
    let name = tidy(info["alias"].as_str().unwrap_or(""));
    Some(Light {
        id: info["deviceId"].as_str().filter(|id| !id.is_empty()).map_or(ip.to_string(), tidy),
        name: if name.is_empty() { "Kasa light".into() } else { name },
        port: PORT,
        is_strip: info["length"].is_number(),
        ..Light::new(Brand::Kasa, ip)
    })
}

struct Bulb {
    ip: Ipv4Addr,
    is_strip: bool,
}

fn message(color: Rgb, is_strip: bool) -> Value {
    let (hue, strength, brightness) = to_hsv(color);
    let mut how = json!({ "on_off": 0, "mode": "normal" });
    if color != Rgb::BLACK {
        let percent = |amount: f64| (amount * 100.0).round() as u8;
        how = json!({ "on_off": 1, "mode": "normal", "ignore_default": 1, "hue": hue.round() as u16, "saturation": percent(strength), "brightness": percent(brightness).max(1), "color_temp": 0 });
    }
    if is_strip {
        how["transition"] = 200.into();
        return json!({ "smartlife.iot.lightStrip": { "set_light_state": how } });
    }
    how["transition_period"] = 200.into();
    json!({ "smartlife.iot.smartbulb.lightingservice": { "transition_light_state": how } })
}

impl Bulb {
    fn say(&self, words: &Value) -> Option<()> {
        let mut line = TcpStream::connect_timeout(&SocketAddr::from((self.ip, PORT)), PATIENCE).ok()?;
        line.set_read_timeout(Some(PATIENCE)).ok()?;
        line.set_write_timeout(Some(PATIENCE)).ok()?;
        let words = scramble(words.to_string().as_bytes());
        line.write_all(&[&(words.len() as u32).to_be_bytes()[..], &words].concat()).ok()?;
        line.read_exact(&mut [0; 4]).ok() // it's done once it starts to answer
    }
}

impl Lights for Bulb {
    const GAP: Duration = Duration::from_millis(250); // it glides in between
    const REPEATS: u32 = 1; // so you can still change it in the Kasa app

    fn paint(&mut self, colors: &[Rgb]) -> bool {
        self.say(&message(colors.first().copied().unwrap_or(Rgb::BLACK), self.is_strip)).is_some()
    }
}

pub fn describe(light: Light, address: String) -> Device {
    let Light { ip, is_strip, .. } = light;
    let kind = if is_strip { Kind::LedStrip } else { Kind::Light };
    stream::describe(light.name, kind, light.positions, Stream::start(address, move || Bulb { ip, is_strip }))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn read(words: &[u8]) -> Value {
        serde_json::from_slice(&unscramble(words)).unwrap_or_default()
    }

    pub fn answer(info: Value) -> Vec<u8> {
        scramble(json!({ "system": { "get_sysinfo": info } }).to_string().as_bytes())
    }

    #[test]
    fn scrambling_works_both_ways() {
        // The start of this well-known question is the same in every program that talks to these.
        assert_eq!(question().words[..8], [0xD0, 0xF2, 0x81, 0xF8, 0x8B, 0xFF, 0x9A, 0xF7]);
        assert_eq!(unscramble(&question().words), br#"{"system":{"get_sysinfo":{}}}"#);
    }

    #[test]
    fn only_color_lights_are_used() {
        let ip = Ipv4Addr::new(192, 168, 1, 5);
        let strip = learn(ip, &answer(json!({ "alias": "Shelf", "deviceId": "80", "is_color": 1, "length": 16 }))).unwrap();
        assert_eq!((strip.name.as_str(), strip.is_strip), ("Shelf", true));
        assert_eq!(learn(ip, &answer(json!({ "alias": "Plug", "relay_state": 1 }))), None);
        assert_eq!(learn(ip, b"odd"), None);
    }

    #[test]
    fn messages_match_openrgb() {
        let bulb = message(Rgb::hex(0x0000FF), false);
        let expected = json!({ "transition_period": 200, "on_off": 1, "mode": "normal", "ignore_default": 1, "hue": 240, "saturation": 100, "brightness": 100, "color_temp": 0 });
        assert_eq!(bulb["smartlife.iot.smartbulb.lightingservice"]["transition_light_state"], expected);
        assert_eq!(message(Rgb::BLACK, true), json!({ "smartlife.iot.lightStrip": { "set_light_state": { "on_off": 0, "mode": "normal", "transition": 200 } } }));
    }
}
