//! WiZ bulbs and strips, from Philips and others. WiZ has no guide for this, so the messages come from two free
//! programs that agree with each other: pywizlight and OpenRGB. The whole light is one color.

use std::net::{Ipv4Addr, UdpSocket};
use std::time::Duration;

use serde_json::{Value, json};

use super::{Brand, Light, Question, ask, connect};
use crate::lighting::device::{Device, Kind};
use crate::lighting::effects::Rgb;
use crate::lighting::stream::{self, Lights, Stream};

const PORT: u16 = 38899;

pub fn question() -> Question {
    // It wants a name for whoever asks. These are made up, and `register` false means it won't remember us.
    let about = json!({ "phoneMac": "AAAAAAAAAAAA", "register": false, "phoneIp": "1.2.3.4", "id": "1" });
    let words = json!({ "method": "registration", "params": about }).to_string().into_bytes();
    Question { brand: Brand::Wiz, words, group: None, port: PORT, answer_port: 0 }
}

pub fn learn(ip: Ipv4Addr, answer: &[u8]) -> Option<Light> {
    let answer: Value = serde_json::from_slice(answer).ok()?;
    let id = answer["result"]["mac"].as_str().filter(|id| id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit()))?.to_string();
    let words = json!({ "method": "getSystemConfig", "params": {} }).to_string();
    let model = ask(ip, PORT, words.as_bytes(), |answer| {
        let answer: Value = serde_json::from_slice(answer).ok()?;
        Some(answer["result"]["moduleName"].as_str()?.to_uppercase())
    })?;
    // WiZ also makes white bulbs and plugs, which can't do colors.
    model.contains("RGB").then(|| Light { brand: Brand::Wiz, ip, id, name: "WiZ light".into(), positions: vec![(0.5, 0.5)], port: PORT })
}

struct Bulb {
    ip: Ipv4Addr,
    line: Option<UdpSocket>,
}

fn message(color: Rgb) -> Vec<u8> {
    // It ignores black, so switch it off instead.
    let how = if color == Rgb::BLACK {
        json!({ "state": false })
    } else {
        json!({ "state": true, "r": color.r, "g": color.g, "b": color.b, "c": 0, "w": 0, "dimming": 100 })
    };
    json!({ "method": "setPilot", "params": how }).to_string().into_bytes()
}

impl Lights for Bulb {
    const GAP: Duration = Duration::from_millis(200); // it blends from one color to the next by itself
    const REPEAT: Duration = Duration::from_secs(1);
    const REPEATS: u32 = 2; // so you can still change it in the WiZ app

    fn paint(&mut self, colors: &[Rgb]) -> bool {
        if self.line.is_none() {
            self.line = connect(self.ip, PORT).ok();
        }
        let color = colors.first().copied().unwrap_or(Rgb::BLACK);
        let worked = self.line.as_ref().is_some_and(|line| line.send(&message(color)).is_ok());
        if !worked {
            self.line = None;
        }
        worked
    }
}

pub fn describe(light: Light, address: String) -> Device {
    let ip = light.ip;
    stream::describe(light.name, Kind::Light, light.positions, Stream::start(address, move || Bulb { ip, line: None }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn black_switches_it_off() {
        let read = |color| serde_json::from_slice::<Value>(&message(color)).unwrap()["params"].clone();
        assert_eq!(read(Rgb::BLACK), json!({ "state": false }));
        assert_eq!(read(Rgb::hex(0xFF8000)), json!({ "state": true, "r": 255, "g": 128, "b": 0, "c": 0, "w": 0, "dimming": 100 }));
    }
}
