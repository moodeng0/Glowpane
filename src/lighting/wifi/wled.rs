//! WLED, the free software on lots of light strips. Every light on the strip gets its own color.
//! How it works: https://kno.wled.ge/interfaces/udp-realtime/ and https://kno.wled.ge/interfaces/json-api/

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::Duration;

use serde_json::Value;

use super::{Brand, Light, PATIENCE, Question, connect, tidy};
use crate::lighting::device::{Device, Kind};
use crate::lighting::effects::Rgb;
use crate::lighting::stream::{self, Lights, Stream};

/// The strip goes back to its own look this many seconds after we stop talking to it.
const HOLD: u8 = 5;
/// The most lights that fit in one message.
const AT_ONCE: usize = 489;

/// "Who is a WLED?", in the way devices look each other up by name on a home network (mDNS).
pub fn question() -> Question {
    let mut words = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0]; // one question
    words.extend(b"\x05_wled\x04_tcp\x05local\x00");
    words.extend([0, 12, 0x80, 1]); // "which devices are there", and answer only me
    Question { brand: Brand::Wled, words, group: Some(Ipv4Addr::new(224, 0, 0, 251)), port: 5353, answer_port: 0 }
}

pub fn learn(ip: Ipv4Addr, answer: &[u8]) -> Option<Light> {
    if !answer.windows(6).any(|part| part.eq_ignore_ascii_case(b"\x05_wled")) {
        return None;
    }
    let page = talk(ip, "GET /json/info HTTP/1.0", "")?;
    let (from, to) = (page.find('{')?, page.rfind('}')?);
    read_info(ip, &serde_json::from_str(page.get(from..=to)?).ok()?)
}

fn read_info(ip: Ipv4Addr, info: &Value) -> Option<Light> {
    let count = info["leds"]["count"].as_u64().filter(|count| (1..=5000).contains(count))? as usize;
    let size = |side: &str| info["leds"]["matrix"][side].as_u64().unwrap_or(0) as usize;
    let (wide, tall) = (size("w"), size("h"));
    let positions = if wide > 0 && wide * tall == count {
        (0..count).map(|i| (((i % wide) as f64 + 0.5) / wide as f64, ((i / wide) as f64 + 0.5) / tall as f64)).collect()
    } else {
        stream::in_a_line(count)
    };
    let name = tidy(info["name"].as_str().unwrap_or(""));
    Some(Light {
        brand: Brand::Wled,
        ip,
        id: info["mac"].as_str().filter(|id| !id.is_empty()).map_or(ip.to_string(), tidy),
        name: if name.is_empty() || name == "WLED" { "WLED strip".into() } else { name },
        positions,
        port: info["udpport"].as_u64().and_then(|port| port.try_into().ok()).unwrap_or(21324),
    })
}

/// Sends a small web request to the strip and gives back the whole answer.
fn talk(ip: Ipv4Addr, request: &str, data: &str) -> Option<String> {
    let mut line = TcpStream::connect_timeout(&SocketAddr::from((ip, 80)), PATIENCE).ok()?;
    line.set_read_timeout(Some(PATIENCE)).ok()?;
    line.set_write_timeout(Some(PATIENCE)).ok()?;
    let about = if data.is_empty() { String::new() } else { format!("Content-Type: application/json\r\nContent-Length: {}\r\n", data.len()) };
    line.write_all(format!("{request}\r\nHost: {ip}\r\n{about}Connection: close\r\n\r\n{data}").as_bytes()).ok()?;
    let mut answer = vec![];
    let _ = line.take(200_000).read_to_end(&mut answer); // some strips never hang up, so use what came
    Some(String::from_utf8_lossy(&answer).into_owned())
}

struct Strip {
    ip: Ipv4Addr,
    port: u16,
    line: Option<UdpSocket>,
}

fn messages(colors: &[Rgb]) -> impl Iterator<Item = Vec<u8>> {
    colors.chunks(AT_ONCE).enumerate().map(|(part, colors)| {
        let [high, low] = ((part * AT_ONCE) as u16).to_be_bytes();
        let mut message = vec![4, HOLD, high, low]; // 4 = "colors, starting at this light"
        message.extend(colors.iter().flat_map(|c| [c.r, c.g, c.b]));
        message
    })
}

impl Lights for Strip {
    const GAP: Duration = Duration::from_millis(33);
    const REPEAT: Duration = Duration::from_secs(2); // well before it goes back to its own look

    fn paint(&mut self, colors: &[Rgb]) -> bool {
        if self.line.is_none() {
            self.line = connect(self.ip, self.port).ok();
        }
        let worked = self.line.as_ref().is_some_and(|line| messages(colors).all(|message| line.send(&message).is_ok()));
        if !worked {
            self.line = None;
        }
        worked
    }

    // Otherwise it would go back to its own look.
    fn turn_off(&mut self) {
        talk(self.ip, "POST /json/state HTTP/1.0", r#"{"on":false,"live":false}"#);
    }
}

pub fn describe(light: Light, address: String) -> Device {
    let Light { ip, port, name, positions, .. } = light;
    stream::describe(name, Kind::LedStrip, positions, Stream::start(address, move || Strip { ip, port, line: None }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 5);

    #[test]
    fn long_strips_need_several_messages() {
        let all: Vec<Vec<u8>> = messages(&vec![Rgb::hex(0x010203); 1000]).collect();
        assert_eq!(all.iter().map(Vec::len).collect::<Vec<_>>(), [4 + 489 * 3, 4 + 489 * 3, 4 + 22 * 3]);
        assert_eq!(all[0][..7], [4, 5, 0, 0, 1, 2, 3]);
        assert_eq!(all[2][..4], [4, 5, 3, 210]); // 978
    }

    #[test]
    fn info_is_read_and_odd_answers_are_ignored() {
        let info = serde_json::json!({ "name": "Desk", "mac": "aabbcc", "udpport": 21325, "leds": { "count": 6, "matrix": { "w": 3, "h": 2 } } });
        let light = read_info(IP, &info).unwrap();
        assert_eq!((light.name.as_str(), light.id.as_str(), light.port), ("Desk", "aabbcc", 21325));
        assert_eq!(light.positions[5], (2.5 / 3.0, 0.75));
        let plain = read_info(IP, &serde_json::json!({ "leds": { "count": 2 } })).unwrap();
        assert_eq!((plain.name.as_str(), plain.port, plain.positions), ("WLED strip", 21324, vec![(0.25, 0.5), (0.75, 0.5)]));
        for odd in [serde_json::json!({}), serde_json::json!([1]), serde_json::json!({ "leds": { "count": 0 } }), serde_json::json!({ "leds": { "count": 99999999 } })] {
            assert_eq!(read_info(IP, &odd), None);
        }
        assert_eq!(learn(IP, b"some other device"), None);
    }
}
