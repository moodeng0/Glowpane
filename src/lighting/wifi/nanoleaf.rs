//! Nanoleaf panels and lines. Each panel gets its own color. They only listen to programs that asked while the panels
//! were waiting for it, which they do after you hold their power button. The messages come from OpenRGB and aionanoleaf.

use std::net::{Ipv4Addr, UdpSocket};
use std::time::Duration;

use serde_json::{Value, json};

use super::{Brand, Keys, Light, Question, WantsButton, connect, look_up, tidy};
use crate::lighting::device::{Device, Kind};
use crate::lighting::effects::Rgb;
use crate::lighting::stream::{self, Lights, Stream};
use crate::setup::web::Nearby;

const PORT: u16 = 16021;
/// Where live colors go, except on the first Light Panels. Those say it themselves.
const LIVE_PORT: u16 = 60222;
/// Shapes in the list that don't light up: the microphone, controllers, connectors and power plugs.
const NOT_LIGHTS: [u64; 5] = [1, 12, 16, 19, 20];

pub fn question() -> Question {
    look_up(Brand::Nanoleaf, b"\x0c_nanoleafapi")
}

pub fn learn(ip: Ipv4Addr, answer: &[u8], keys: &Keys) -> Result<Vec<Light>, WantsButton> {
    if !answer.windows(13).any(|part| part.eq_ignore_ascii_case(b"\x0c_nanoleafapi")) {
        return Ok(vec![]);
    }
    let Ok(panels) = Nearby::new(ip, PORT, false) else { return Ok(vec![]) };
    let read = |key: &str| panels.json("GET", &format!("/api/v1/{key}/"), None).map(|info| read_info(ip, key, &info));
    for key in keys.of(Brand::Nanoleaf) {
        match read(&key) {
            Ok(light) => return Ok(light.into_iter().collect()),
            Err(why) if why.ends_with("401") => {} // from other panels
            Err(_) => return Ok(vec![]),           // no answer, so try again later
        }
    }
    match panels.json("POST", "/api/v1/new", None) {
        Ok(reply) => {
            let key = reply["auth_token"].as_str().filter(|key| keys.add(Brand::Nanoleaf, key));
            Ok(key.and_then(|key| read(key).ok().flatten()).into_iter().collect())
        }
        Err(why) if why.ends_with("403") => Err(WantsButton),
        Err(_) => Ok(vec![]),
    }
}

fn read_info(ip: Ipv4Addr, key: &str, info: &Value) -> Option<Light> {
    let list = info["panelLayout"]["layout"]["positionData"].as_array()?;
    let panels: Vec<(u16, f64, f64)> = list
        .iter()
        .filter(|panel| !panel["shapeType"].as_u64().is_some_and(|shape| NOT_LIGHTS.contains(&shape)))
        .filter_map(|panel| Some((panel["panelId"].as_u64()?.try_into().ok()?, panel["x"].as_f64()?, panel["y"].as_f64()?)))
        .take(500)
        .collect();
    if panels.is_empty() {
        return None;
    }
    // Their places on the wall, from 0 to 1. They count up from the bottom and we count down from the top.
    let place = |of: fn(&(u16, f64, f64)) -> f64| {
        let (low, high) = panels.iter().map(of).fold((f64::MAX, f64::MIN), |(low, high), at| (low.min(at), high.max(at)));
        move |panel| if high > low { (of(panel) - low) / (high - low) } else { 0.5 }
    };
    let (across, up) = (place(|panel| panel.1), place(|panel| panel.2));
    let name = tidy(info["name"].as_str().unwrap_or(""));
    Some(Light {
        id: info["serialNo"].as_str().filter(|id| !id.is_empty()).map_or(ip.to_string(), tidy),
        name: if name.is_empty() { "Nanoleaf".into() } else { name },
        positions: panels.iter().map(|panel| (across(panel), 1.0 - up(panel))).collect(),
        port: if info["model"] == "NL22" { 0 } else { LIVE_PORT },
        secret: key.into(),
        parts: panels.iter().map(|panel| panel.0).collect(),
        ..Light::new(Brand::Nanoleaf, ip)
    })
}

struct Panels {
    ip: Ipv4Addr,
    /// 0 for the first Light Panels.
    port: u16,
    path: String,
    ids: Vec<u16>,
    line: Option<UdpSocket>,
}

fn message(ids: &[u16], colors: &[Rgb], is_first_kind: bool) -> Vec<u8> {
    const GLIDE: u8 = 1; // tenths of a second to get there
    let count = ids.len() as u16;
    let panels = ids.iter().zip(colors);
    if is_first_kind {
        return [count as u8].into_iter().chain(panels.flat_map(|(id, c)| [*id as u8, 1, c.r, c.g, c.b, 0, GLIDE])).collect();
    }
    let [high, low] = count.to_be_bytes();
    let panels = panels.flat_map(|(id, c)| [(id >> 8) as u8, *id as u8, c.r, c.g, c.b, 0, 0, GLIDE]);
    [high, low].into_iter().chain(panels).collect()
}

impl Panels {
    fn tell(&self, what: &str, words: Value) -> Option<Value> {
        Nearby::new(self.ip, PORT, false).ok()?.json("PUT", &format!("{}{what}", self.path), Some(words)).ok()
    }

    // Asks for live colors.
    fn start(&self) -> Option<UdpSocket> {
        self.tell("state", json!({ "on": { "value": true }, "brightness": { "value": 100 } }))?;
        let version = if self.port == 0 { "v1" } else { "v2" };
        let reply = self.tell("effects", json!({ "write": { "command": "display", "animType": "extControl", "extControlVersion": version } }))?;
        let port = if self.port == 0 { reply["streamControlPort"].as_u64()?.try_into().ok()? } else { self.port };
        connect(self.ip, port).ok()
    }
}

impl Lights for Panels {
    const GAP: Duration = Duration::from_millis(100);
    const REPEATS: u32 = 2; // so you can still change it in the Nanoleaf app

    fn paint(&mut self, colors: &[Rgb]) -> bool {
        if self.line.is_none() {
            self.line = self.start();
        }
        let worked = self.line.as_ref().is_some_and(|line| line.send(&message(&self.ids, colors, self.port == 0)).is_ok());
        if !worked {
            self.line = None;
        }
        worked
    }

    fn turn_off(&mut self) {
        self.tell("state", json!({ "on": { "value": false } }));
        self.line = None; // so it's switched on again next time
    }
}

pub fn describe(light: Light, address: String) -> Device {
    let Light { ip, port, name, positions, secret, parts: ids, .. } = light;
    let path = format!("/api/v1/{secret}/");
    stream::describe(name, Kind::Light, positions, Stream::start(address, move || Panels { ip, port, path, ids, line: None }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_match_openrgb() {
        let (ids, colors) = ([0x0102, 5], [Rgb::hex(0x0A0B0C), Rgb::hex(0xFF0010)]);
        assert_eq!(message(&ids, &colors, false), [0, 2, 1, 2, 10, 11, 12, 0, 0, 1, 0, 5, 255, 0, 16, 0, 0, 1]);
        assert_eq!(message(&ids[1..], &colors, true), [1, 5, 1, 10, 11, 12, 0, 1]);
    }

    #[test]
    fn panels_know_where_they_are_and_controllers_are_left_out() {
        let ip = Ipv4Addr::new(192, 168, 1, 5);
        let panel = |id: u16, x: i32, y: i32, shape: u8| json!({ "panelId": id, "x": x, "y": y, "o": 0, "shapeType": shape });
        let info = |list: Vec<Value>| json!({ "name": "Wall", "serialNo": "S1", "model": "NL42", "panelLayout": { "layout": { "positionData": list } } });
        let light = read_info(ip, "key", &info(vec![panel(7, 100, 0, 7), panel(0, 0, 0, 12), panel(9, 300, 50, 7)])).unwrap();
        assert_eq!((light.parts, light.positions, light.port), (vec![7, 9], vec![(0.0, 1.0), (1.0, 0.0)], LIVE_PORT));
        assert_eq!(read_info(ip, "key", &info(vec![panel(7, 4, 4, 7)])).unwrap().positions, [(0.5, 0.5)]);
        assert_eq!(read_info(ip, "key", &info(vec![])), None);
        assert_eq!(read_info(ip, "key", &json!([1])), None);
    }
}
