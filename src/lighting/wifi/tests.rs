//! Pretend lights on this PC, which answer the way the real ones do.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use serde_json::{Value, json};

use super::*;
use crate::lighting::effects::{Effect, Look, Rgb};

type Log = Arc<Mutex<Vec<Vec<u8>>>>;

/// Listens like a light would. `answer` says what to send back, and to which port if it isn't the asker's.
fn listen(ip: Ipv4Addr, port: u16, answer: impl Fn(&[u8]) -> Option<(Vec<u8>, Option<u16>)> + Send + 'static) -> Log {
    let socket = UdpSocket::bind((ip, port)).unwrap();
    let log = Log::default();
    let heard = log.clone();
    std::thread::spawn(move || {
        let mut space = [0; 4096];
        loop {
            // Windows reports it here when nobody got the last answer.
            let Ok((length, mut from)) = socket.recv_from(&mut space) else { continue };
            match answer(&space[..length]) {
                Some((words, port)) => {
                    port.inspect(|port| from.set_port(*port));
                    let _ = socket.send_to(&words, from);
                }
                None => heard.lock().unwrap().push(space[..length].to_vec()),
            }
        }
    });
    log
}

fn json_of(words: &[u8]) -> Value {
    serde_json::from_slice(words).unwrap_or_default()
}

/// Gives back what was sent to its web page, and its live colors.
fn pretend_wled(ip: Ipv4Addr) -> (Log, Log) {
    // It answers with its own name in the message.
    listen(ip, PRETEND_PORT, |words| Some((words.to_vec(), None)));
    let (pages, heard) = (TcpListener::bind((ip, 80)).unwrap(), Log::default());
    let log = heard.clone();
    std::thread::spawn(move || {
        for page in pages.incoming() {
            let mut page = page.unwrap();
            let mut request = [0; 2048];
            let mut length = page.read(&mut request).unwrap_or(0);
            let info = json!({ "ver": "0.15.0", "name": "Desk strip", "mac": "a1b2c3d4e5f6", "udpport": 21324, "leds": { "count": 30, "rgbw": false } });
            if request.starts_with(b"POST") {
                if !request[..length].ends_with(b"}") {
                    length += page.read(&mut request[length..]).unwrap_or(0);
                }
                heard.lock().unwrap().push(request[..length].to_vec());
            }
            let _ = page.write_all(format!("HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{info}").as_bytes());
        }
    });
    (log, listen(ip, 21324, |_| None))
}

fn pretend_govee(ip: Ipv4Addr) -> Log {
    let about = json!({ "msg": { "cmd": "scan", "data": { "ip": ip.to_string(), "device": "1F:80:C5:32:32:36:72:4E", "sku": "H619A" } } });
    listen(ip, 4001, move |words| (json_of(words)["msg"]["cmd"] == "scan").then(|| (about.to_string().into_bytes(), Some(4002))));
    listen(ip, 4003, |_| None)
}

/// `zones` is how many colors it can show, or `None` for a plain bulb, which doesn't answer that question.
fn pretend_lifx(ip: Ipv4Addr, name: &'static str, zones: Option<u16>) -> Log {
    listen(ip, 56700, move |words| {
        let mut reply = words[..36].to_vec();
        let mut finish = |what: u16, data: &[u8]| {
            reply[8..14].copy_from_slice(&[0xD0, 0x73, 0xD5, 1, 2, ip.octets()[3]]);
            reply[32..34].copy_from_slice(&what.to_le_bytes());
            reply.extend(data);
            Some((reply.clone(), None))
        };
        match u16::from_le_bytes([words[32], words[33]]) {
            2 => finish(3, &[1, 0x7C, 0xDD, 0, 0]),
            101 => {
                let mut state = vec![0; 52];
                state[12..12 + name.len()].copy_from_slice(name.as_bytes());
                finish(107, &state)
            }
            511 => match zones {
                Some(zones) => finish(512, &[&zones.to_le_bytes()[..], &[0; 659]].concat()),
                None => Some((vec![], Some(9))), // nobody hears this
            },
            _ => None,
        }
    })
}

fn pretend_wiz(ip: Ipv4Addr, model: &'static str) -> Log {
    listen(ip, 38899, move |words| {
        let answer = match json_of(words)["method"].as_str()? {
            "registration" => json!({ "method": "registration", "env": "pro", "result": { "mac": "a8bb50aabbcc", "success": true } }),
            "getSystemConfig" => json!({ "method": "getSystemConfig", "env": "pro", "result": { "mac": "a8bb50aabbcc", "moduleName": model } }),
            _ => return None,
        };
        Some((answer.to_string().into_bytes(), None))
    })
}

fn on_this_pc(last: u8) -> Ipv4Addr {
    Ipv4Addr::new(127, 0, 0, last)
}

/// Tests that look for lights take turns, because Govee's answers all come to the same port.
static TURN: Mutex<()> = Mutex::new(());

fn wait_for(what: &str, test: &dyn Fn() -> bool) {
    let started = Instant::now();
    while !test() {
        assert!(started.elapsed() < Duration::from_secs(12), "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn every_brand_is_found_and_gets_its_colors() {
    let _turn = TURN.lock().unwrap_or_else(|broken| broken.into_inner());
    let ips: Vec<Ipv4Addr> = (31..=36).map(on_this_pc).collect();
    let (wled_pages, wled) = pretend_wled(ips[0]);
    let govee = pretend_govee(ips[1]);
    let bulb = pretend_lifx(ips[2], "Lamp", None);
    let strip = pretend_lifx(ips[3], "Shelf", Some(16));
    let wiz = pretend_wiz(ips[4], "ESP01_SHRGB1C_31");
    let white = pretend_wiz(ips[5], "ESP56_SHTW3_01");
    let reach = Reach { from: vec![Ipv4Addr::LOCALHOST], only: Some(ips) };

    let mut lights = look_around(&reach, &[]);
    lights.sort_by_key(|light| light.ip);
    let about: Vec<_> = lights.iter().map(|light| (light.brand, light.name.as_str(), light.positions.len())).collect();
    let expected = [(Brand::Wled, "Desk strip", 30), (Brand::Govee, "Govee H619A", 20), (Brand::Lifx, "Lamp", 1), (Brand::Lifx, "Shelf", 16), (Brand::Wiz, "WiZ light", 1)];
    assert_eq!(about, expected);
    for _ in 0..4 {
        let mut again = look_around(&reach, &lights);
        again.sort_by_key(|light| light.ip);
        assert_eq!(again, lights, "and it finds them again");
    }

    let devices: Vec<Device> = lights.into_iter().map(|light| light.clone().describe(light.address())).collect();
    assert_eq!(devices[0].key, "Wled a1b2c3d4e5f6");
    std::thread::sleep(Duration::from_millis(300));
    for log in [&wled, &govee, &bulb, &strip, &wiz, &white] {
        assert!(log.lock().unwrap().is_empty(), "nothing changes before you pick a color");
    }

    let red = Rgb::hex(0xFF0000);
    for device in &devices {
        assert!(device.has_live_colors() && device.can_show(Effect::Fire));
        device.direct.as_ref().unwrap().play(vec![red; device.light_count()]);
    }
    let last = |log: &Log| log.lock().unwrap().last().cloned().unwrap_or_default();
    wait_for("WLED gets red", &|| last(&wled) == [&[4, 5, 0, 0][..], &[255, 0, 0].repeat(30)].concat());
    wait_for("Govee gets red", &|| govee.lock().unwrap().len() >= 4);
    let commands: Vec<String> = govee.lock().unwrap()[..4].iter().map(|words| json_of(words)["msg"]["cmd"].as_str().unwrap().into()).collect();
    assert_eq!(commands, ["turn", "brightness", "razer", "razer"]);
    let kinds = |log: &Log| log.lock().unwrap().iter().map(|words| u16::from_le_bytes([words[32], words[33]])).collect::<Vec<_>>();
    wait_for("the bulb gets red", &|| kinds(&bulb).starts_with(&[102, 117]));
    wait_for("the strip gets red", &|| kinds(&strip).starts_with(&[510, 117]));
    wait_for("WiZ gets red", &|| json_of(&last(&wiz))["params"]["r"] == 255);
    assert!(white.lock().unwrap().is_empty(), "white bulbs are left alone");

    // WLED needs to hear from us every few seconds, or it goes back to its own look.
    let count = wled.lock().unwrap().len();
    wait_for("WLED is told again", &|| wled.lock().unwrap().len() > count);

    for device in &devices {
        let direct = device.direct.as_ref().unwrap();
        direct.play(vec![Rgb::BLACK; device.light_count()]);
        direct.turn_off();
    }
    wait_for("WLED is off", &|| String::from_utf8_lossy(&last(&wled_pages)).ends_with(r#"{"on":false,"live":false}"#));
    wait_for("Govee is off", &|| json_of(&last(&govee)) == json!({ "msg": { "cmd": "turn", "data": { "value": 0 } } }));
    wait_for("the bulb is off", &|| last(&bulb).ends_with(&[117, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
}

#[test]
fn switching_it_off_lets_go_of_the_lights() {
    let _turn = TURN.lock().unwrap_or_else(|broken| broken.into_inner());
    let ip = on_this_pc(41);
    pretend_wiz(ip, "ESP01_SHRGB1C_31");
    let (found, calls) = (Arc::new(Mutex::new(vec![])), Arc::new(AtomicUsize::new(0)));
    let (keep, stop) = channel();
    let (lights, counter) = (found.clone(), calls.clone());
    let reach = Reach { from: vec![Ipv4Addr::LOCALHOST], only: Some(vec![ip]) };
    let searching = std::thread::spawn(move || search(&reach, &lights, &stop, &|| _ = counter.fetch_add(1, Relaxed)));
    wait_for("it's found", &|| found.lock().unwrap().len() == 1);
    assert_eq!(calls.load(Relaxed), 1);
    drop(keep);
    wait_for("the search ends", &|| searching.is_finished());

    let finder = Finder { found, ..Default::default() };
    let counter = calls.clone();
    finder.set_on(false, move || _ = counter.fetch_add(1, Relaxed)); // it was off already, so nothing to do
    assert_eq!((finder.lights().len(), calls.load(Relaxed)), (1, 1));
    *finder.searching.lock().unwrap() = Some(channel().0);
    let counter = calls.clone();
    finder.set_on(false, move || _ = counter.fetch_add(1, Relaxed));
    assert_eq!((finder.lights().len(), calls.load(Relaxed)), (0, 2));
}

#[test]
fn only_lights_at_home_are_allowed() {
    let reach = Reach { from: vec![], only: None };
    for (ip, is_home) in [([192, 168, 0, 9], true), ([10, 0, 0, 9], true), ([172, 16, 0, 9], true), ([8, 8, 8, 8], false), ([172, 40, 0, 9], false)] {
        assert_eq!(reach.allows(Ipv4Addr::from(ip)), is_home);
    }
    assert_eq!(reach.targets(None, 5), [SocketAddrV4::new(Ipv4Addr::BROADCAST, 5)]);
}

#[test]
fn lights_that_openrgb_has_are_recognized() {
    assert!(is_same("IP: 192.168.1.5", "wiz 192.168.1.5"));
    assert!(is_same("E1.31: 192.168.1.5, Universe 1", "wled 192.168.1.5"));
    assert!(!is_same("IP: 192.168.1.50", "wiz 192.168.1.5"));
    assert!(!is_same("", "wiz 192.168.1.5") && !is_same("HID: something", r"\\?\hid#vid_1e7d&pid_2d00"));
    assert_eq!(tidy("Desk\u{7}\r\n strip  "), "Desk strip");
}

#[test]
fn a_look_reaches_a_strip_light_by_light() {
    let light = Light { brand: Brand::Wled, ip: on_this_pc(51), id: "x".into(), name: "Strip".into(), positions: crate::lighting::stream::in_a_line(10), port: 21324 };
    let device = light.clone().describe(light.address());
    device.set_look(Look::new(Effect::Rainbow, Rgb::WHITE), true, false, None);
    let shown = device.shown();
    let colors: Vec<Rgb> = device.positions.iter().map(|(x, y)| shown.at(*x, *y)).collect();
    assert!(colors.windows(2).all(|two| two[0] != two[1]), "{colors:?}");
}
