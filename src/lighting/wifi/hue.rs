//! Philips Hue lamps. They hang off a bridge, which only listens to programs that asked while its button was pressed.
//! The messages come from aiohue and phue, two free programs that agree with each other.

use std::net::Ipv4Addr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Brand, Keys, Light, Question, WantsButton, look_up, tidy};
use crate::lighting::device::{Device, Kind};
use crate::lighting::effects::{Rgb, to_hsv};
use crate::lighting::stream::{self, Lights, Stream};
use crate::setup::web::Nearby;

const SECURE: u16 = 443;

pub fn question() -> Question {
    look_up(Brand::Hue, b"\x04_hue")
}

pub fn learn(ip: Ipv4Addr, answer: &[u8], keys: &Keys) -> Result<Vec<Light>, WantsButton> {
    const NONE: Result<Vec<Light>, WantsButton> = Ok(vec![]);
    if !answer.windows(5).any(|part| part.eq_ignore_ascii_case(b"\x04_hue")) {
        return NONE;
    }
    // Newer bridges only answer over a secure connection, and the oldest only without one.
    let reach = |port| {
        let bridge = Nearby::new(ip, port, port == SECURE).ok()?;
        let id = bridge.json("GET", "/api/config", None).ok()?["bridgeid"].as_str().map(tidy)?;
        Some((bridge, port, id))
    };
    let Some((bridge, port, id)) = reach(SECURE).or_else(|| reach(80)) else { return NONE };

    let lamps = |key: &str| Some(read_lamps(ip, port, &id, key, &bridge.json("GET", &format!("/api/{key}/lights"), None).ok()?));
    for key in keys.of(Brand::Hue) {
        match lamps(&key) {
            Some(Some(lamps)) => return Ok(lamps),
            Some(None) => {}     // from another bridge, or taken back in the Hue app
            None => return NONE, // no answer, so try again later
        }
    }
    let Ok(reply) = bridge.json("POST", "/api", Some(json!({ "devicetype": "glowpane#windows" }))) else { return NONE };
    match reply[0]["success"]["username"].as_str() {
        Some(key) if keys.add(Brand::Hue, key) => Ok(lamps(key).flatten().unwrap_or_default()),
        _ if reply[0]["error"]["type"] == 101 => Err(WantsButton),
        _ => NONE,
    }
}

/// `None` if the bridge doesn't know the key.
fn read_lamps(ip: Ipv4Addr, port: u16, bridge: &str, key: &str, list: &Value) -> Option<Vec<Light>> {
    let lamps = list.as_object()?.iter().filter_map(|(number, lamp)| {
        lamp["state"]["hue"].as_u64()?; // white lamps and plugs don't have one
        let name = tidy(lamp["name"].as_str().unwrap_or(""));
        Some(Light {
            id: format!("{bridge} {}", lamp["uniqueid"].as_str().map_or(number.clone(), tidy)),
            name: if name.is_empty() { "Hue lamp".into() } else { name },
            port,
            secret: key.into(),
            parts: vec![number.parse().ok()?],
            ..Light::new(Brand::Hue, ip)
        })
    });
    Some(lamps.collect())
}

struct Lamp {
    ip: Ipv4Addr,
    port: u16,
    path: String,
    line: Option<Nearby>,
    is_on: bool,
}

fn message(color: Rgb, is_on: bool) -> Value {
    if color == Rgb::BLACK {
        return json!({ "on": false, "transitiontime": 4 });
    }
    let (hue, strength, brightness) = to_hsv(color);
    let mut words = json!({
        "hue": (hue / 360.0 * 65535.0).round() as u16,
        "sat": (strength * 254.0).round() as u8,
        "bri": (brightness * 254.0).round().max(1.0) as u8,
        "transitiontime": 4, // tenths of a second, so it glides from one color to the next
    });
    if !is_on {
        words["on"] = true.into(); // only when needed, because every part of a message slows the bridge down
    }
    words
}

/// The bridge can pass on about ten messages a second, for all its lamps together.
fn take_turn(send: impl FnOnce() -> bool) -> bool {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|broken| broken.into_inner());
    if let Some(last) = *last {
        std::thread::sleep(Duration::from_millis(100).saturating_sub(last.elapsed()));
    }
    let worked = send();
    *last = Some(Instant::now());
    worked
}

impl Lights for Lamp {
    const GAP: Duration = Duration::from_millis(400);
    const REPEATS: u32 = 1; // so you can still change it in the Hue app

    fn paint(&mut self, colors: &[Rgb]) -> bool {
        let color = colors.first().copied().unwrap_or(Rgb::BLACK);
        if self.line.is_none() {
            self.line = Nearby::new(self.ip, self.port, self.port == SECURE).ok();
        }
        let Some(line) = &self.line else { return false };
        let worked = take_turn(|| line.json("PUT", &self.path, Some(message(color, self.is_on))).is_ok());
        self.is_on = worked && color != Rgb::BLACK;
        if !worked {
            self.line = None;
        }
        worked
    }
}

pub fn describe(light: Light, address: String) -> Device {
    let Light { ip, port, name, positions, secret, parts, .. } = light;
    let path = format!("/api/{secret}/lights/{}/state", parts[0]);
    stream::describe(name, Kind::Light, positions, Stream::start(address, move || Lamp { ip, port, path, line: None, is_on: false }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_fit_what_the_bridge_takes() {
        assert_eq!(message(Rgb::hex(0x00FF00), true), json!({ "hue": 21845, "sat": 254, "bri": 254, "transitiontime": 4 }));
        assert_eq!(message(Rgb::hex(0x010101), false), json!({ "on": true, "hue": 0, "sat": 0, "bri": 1, "transitiontime": 4 }));
        assert_eq!(message(Rgb::BLACK, true)["on"], false);
    }

    #[test]
    fn only_lamps_with_colors_are_used() {
        let ip = Ipv4Addr::new(192, 168, 1, 5);
        let list = json!({
            "1": { "name": "Desk", "uniqueid": "00:17:88", "state": { "on": true, "hue": 5, "sat": 9, "bri": 3 } },
            "2": { "name": "Hall", "state": { "on": true, "bri": 3 } },
        });
        let lamps = read_lamps(ip, 443, "ab", "key", &list).unwrap();
        assert_eq!(lamps.len(), 1);
        assert_eq!((lamps[0].name.as_str(), lamps[0].id.as_str(), lamps[0].address().as_str()), ("Desk", "ab 00:17:88", "hue 192.168.1.5 1"));
        assert_eq!(read_lamps(ip, 443, "ab", "old", &json!([{ "error": { "type": 1 } }])), None);
    }
}
