//! Yeelight bulbs and strips. They only listen once "LAN Control" is switched on in the Yeelight app.
//! How it works: https://www.yeelight.com/download/Yeelight_Inter-Operation_Spec.pdf. The whole light is one color.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

use serde_json::{Value, json};

use super::{Brand, Light, PATIENCE, Question, tidy};
use crate::lighting::device::{Device, Kind};
use crate::lighting::effects::Rgb;
use crate::lighting::stream::{self, Lights, Stream};

pub fn question() -> Question {
    let words = b"M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1982\r\nMAN: \"ssdp:discover\"\r\nST: wifi_bulb\r\n".to_vec();
    Question { brand: Brand::Yeelight, words, group: Some(Ipv4Addr::new(239, 255, 255, 250)), port: 1982, answer_port: 0 }
}

pub fn learn(ip: Ipv4Addr, answer: &[u8]) -> Option<Light> {
    let answer = String::from_utf8_lossy(answer);
    let read = |name: &str| answer.lines().filter_map(|line| line.split_once(':')).find(|(own, _)| own.eq_ignore_ascii_case(name)).map(|(_, value)| value.trim());
    let port = read("Location")?.strip_prefix("yeelight://")?.rsplit_once(':')?.1.parse().ok()?;
    // They also make white bulbs, which can't do colors.
    read("support")?.split(' ').find(|what| *what == "set_rgb")?;
    let name = tidy(read("name").unwrap_or(""));
    Some(Light {
        id: read("id").filter(|id| !id.is_empty()).map_or(ip.to_string(), tidy),
        name: if name.is_empty() { "Yeelight".into() } else { name },
        port,
        is_strip: read("model").is_some_and(|model| model.starts_with("strip")),
        ..Light::new(Brand::Yeelight, ip)
    })
}

struct Bulb {
    ip: Ipv4Addr,
    port: u16,
    line: Option<TcpStream>,
}

fn message(color: Rgb) -> Value {
    if color == Rgb::BLACK {
        return json!({ "id": 1, "method": "set_power", "params": ["off", "smooth", 500] });
    }
    // The color only counts for the hue, so brightness goes separately. This does both, and switches it on if needed.
    let brightness = (color.r.max(color.g).max(color.b) as f64 / 2.55).round().max(1.0);
    let number = (color.r as u32) << 16 | (color.g as u32) << 8 | color.b as u32;
    json!({ "id": 1, "method": "set_scene", "params": ["cf", 1, 1, format!("1000,1,{number},{brightness}")] })
}

impl Bulb {
    fn open(&self) -> Option<TcpStream> {
        let line = TcpStream::connect_timeout(&SocketAddr::from((self.ip, self.port)), PATIENCE).ok()?;
        line.set_read_timeout(Some(Duration::from_millis(10))).ok()?;
        line.set_write_timeout(Some(PATIENCE)).ok()?;
        Some(line)
    }
}

impl Lights for Bulb {
    const GAP: Duration = Duration::from_millis(1100); // it turns down more than 60 messages a minute, and glides in between
    const REPEATS: u32 = 1; // so you can still change it in the Yeelight app

    fn paint(&mut self, colors: &[Rgb]) -> bool {
        // Its answers pile up if nobody reads them. No answer is fine, but nothing at all means it hung up.
        let hung_up = |line: &mut TcpStream| match line.read(&mut [0; 4096]) {
            Ok(length) => length == 0,
            Err(problem) => !matches!(problem.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock),
        };
        if self.line.as_mut().is_none_or(hung_up) {
            self.line = self.open();
        }
        let words = format!("{}\r\n", message(colors.first().copied().unwrap_or(Rgb::BLACK)));
        let worked = self.line.as_mut().is_some_and(|line| line.write_all(words.as_bytes()).is_ok());
        if !worked {
            self.line = None;
        }
        worked
    }
}

pub fn describe(light: Light, address: String) -> Device {
    let Light { ip, port, .. } = light;
    let kind = if light.is_strip { Kind::LedStrip } else { Kind::Light };
    stream::describe(light.name, kind, light.positions, Stream::start(address, move || Bulb { ip, port, line: None }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_from_the_guide_are_read() {
        let ip = Ipv4Addr::new(192, 168, 1, 239);
        let answer = |support: &str| format!("HTTP/1.1 200 OK\r\nCache-Control: max-age=3600\r\nExt:\r\nLocation: yeelight://192.168.1.239:55443\r\nid: 0x000000000015243f\r\nmodel: stripe\r\nsupport: get_prop {support}\r\nname: my_bulb\r\n");
        let light = learn(ip, answer("set_ct_abx set_rgb").as_bytes()).unwrap();
        assert_eq!((light.name.as_str(), light.id.as_str(), light.port, light.is_strip), ("my_bulb", "0x000000000015243f", 55443, true));
        assert_eq!(learn(ip, answer("set_ct_abx").as_bytes()), None);
        assert_eq!(learn(ip, b"\xFF:\r\nLocation: http://192.168.1.1:80\r\n"), None);
    }

    #[test]
    fn color_and_brightness_go_together() {
        assert_eq!(message(Rgb::hex(0x800000))["params"], json!(["cf", 1, 1, "1000,1,8388608,50"]));
        assert_eq!(message(Rgb::BLACK)["method"], "set_power");
    }
}
