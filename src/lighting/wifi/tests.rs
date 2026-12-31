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

fn reach(ips: Vec<Ipv4Addr>, name: &str) -> Reach {
    let keys = std::env::temp_dir().join(format!("glowpane-keys-{name}-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&keys);
    Reach { from: vec![Ipv4Addr::LOCALHOST], only: Some(ips), keys: Keys(keys) }
}

/// A web page on a light. `answer` gets the first line and the data, and gives back a status and a page.
fn pretend_page(ip: Ipv4Addr, port: u16, answer: impl Fn(&str, Value) -> (u16, Value) + Send + 'static) {
    let pages = TcpListener::bind((ip, port)).unwrap();
    std::thread::spawn(move || {
        for page in pages.incoming() {
            let mut page = page.unwrap();
            let (mut request, mut space) = (vec![], [0; 4096]);
            let (line, data) = loop {
                let length = page.read(&mut space).unwrap_or(0);
                request.extend(&space[..length]);
                let text = String::from_utf8_lossy(&request).to_string();
                let Some((head, data)) = text.split_once("\r\n\r\n") else { continue };
                let expected = head.lines().find_map(|line| line.strip_prefix("Content-Length: ")).map_or(0, |count| count.parse().unwrap());
                if data.len() >= expected || length == 0 {
                    break (head.lines().next().unwrap().replace(" HTTP/1.1", ""), json_of(data.as_bytes()));
                }
            };
            let (status, words) = answer(&line, data);
            let words = if words.is_null() { String::new() } else { words.to_string() };
            let _ = page.write_all(format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{words}", words.len()).as_bytes());
        }
    });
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
    let reach = reach(ips, "brands");

    let mut lights = look_around(&reach, &[]).0;
    lights.sort_by_key(|light| light.ip);
    let about: Vec<_> = lights.iter().map(|light| (light.brand, light.name.as_str(), light.positions.len())).collect();
    let expected = [(Brand::Wled, "Desk strip", 30), (Brand::Govee, "Govee H619A", 20), (Brand::Lifx, "Lamp", 1), (Brand::Lifx, "Shelf", 16), (Brand::Wiz, "WiZ light", 1)];
    assert_eq!(about, expected);
    for _ in 0..4 {
        let mut again = look_around(&reach, &lights).0;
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
fn lights_with_a_button_are_added_after_you_press_it() {
    let _turn = TURN.lock().unwrap_or_else(|broken| broken.into_inner());
    let (bridge, panels) = (on_this_pc(71), on_this_pc(72));
    for ip in [bridge, panels] {
        listen(ip, PRETEND_PORT, |words| Some((words.to_vec(), None))); // it answers with its own name in the message
    }
    let is_pressed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (lamps, states) = (Log::default(), Log::default());

    let (pressed, log) = (is_pressed.clone(), lamps.clone());
    pretend_page(bridge, 80, move |line, data| match line {
        "GET /api/config" => (200, json!({ "bridgeid": "ECB5FAFFFE123456" })),
        "POST /api" if pressed.load(Relaxed) => (200, json!([{ "success": { "username": "hue-key" } }])),
        "POST /api" => (200, json!([{ "error": { "type": 101, "description": "link button not pressed" } }])),
        "GET /api/hue-key/lights" => {
            let lamp = |name: &str| json!({ "name": name, "uniqueid": name, "state": { "on": false, "hue": 1, "sat": 1, "bri": 1 } });
            (200, json!({ "1": lamp("Desk"), "2": { "name": "Plug", "state": { "on": true } }, "3": lamp("Bed") }))
        }
        "GET /api/another-key/lights" => (200, json!([{ "error": { "type": 1, "description": "unauthorized user" } }])),
        _ if line.starts_with("PUT") => {
            log.lock().unwrap().push(format!("{line} {data}").into_bytes());
            (200, json!([]))
        }
        _ => (404, Value::Null),
    });
    let (pressed, log) = (is_pressed.clone(), states.clone());
    pretend_page(panels, 16021, move |line, data| match line {
        "POST /api/v1/new" if pressed.load(Relaxed) => (200, json!({ "auth_token": "leaf" })),
        "POST /api/v1/new" => (403, Value::Null),
        "GET /api/v1/leaf/" => {
            let panel = |id: u16| json!({ "panelId": id, "x": id * 100, "y": 0, "shapeType": 7 });
            (200, json!({ "name": "Shapes", "serialNo": "S1", "model": "NL42", "panelLayout": { "layout": { "positionData": [panel(1), panel(2), panel(3)] } } }))
        }
        _ if line.starts_with("PUT") => {
            log.lock().unwrap().push(format!("{line} {data}").into_bytes());
            (204, Value::Null)
        }
        _ => (401, Value::Null),
    });
    let live = listen(panels, 60222, |_| None);

    let reach = reach(vec![bridge, panels], "button");
    assert!(reach.keys.add(Brand::Hue, "another-key") && !reach.keys.add(Brand::Hue, "../odd key"));
    let (lights, waiting) = look_around(&reach, &[]);
    assert_eq!((lights.len(), waiting.len()), (0, 2), "{waiting:?}");
    let finder = Finder { waiting: Arc::new(Mutex::new(vec![Brand::Hue])), ..Default::default() };
    assert!(finder.hint().unwrap().contains("Hue"));

    is_pressed.store(true, Relaxed);
    let (mut lights, waiting) = look_around(&reach, &[]);
    assert_eq!(waiting, []);
    is_pressed.store(false, Relaxed);
    let (mut again, waiting) = look_around(&reach, &[]); // as if Glowpane was started again
    for lights in [&mut lights, &mut again] {
        lights.sort_by_key(Light::address);
    }
    assert_eq!((&again, waiting), (&lights, vec![]), "it only has to be pressed once");
    let _ = std::fs::remove_file(&reach.keys.0);
    let addresses: Vec<String> = lights.iter().map(Light::address).collect();
    assert_eq!(addresses, ["hue 127.0.0.71 1", "hue 127.0.0.71 3", "nanoleaf 127.0.0.72"]);

    let devices: Vec<Device> = lights.into_iter().map(|light| light.clone().describe(light.address())).collect();
    for device in &devices {
        device.direct.as_ref().unwrap().play(vec![Rgb::hex(0xFF0000); device.light_count()]);
    }
    let text = |log: &Log| log.lock().unwrap().iter().map(|words| String::from_utf8_lossy(words).to_string()).collect::<Vec<_>>();
    wait_for("both lamps get red", &|| text(&lamps).len() >= 2);
    let mut told = text(&lamps);
    told.sort();
    assert!(told[0].starts_with("PUT /api/hue-key/lights/1/state") && told[0].contains(r#""on":true"#) && told[0].contains(r#""sat":254"#), "{told:?}");
    wait_for("the panels get red", &|| live.lock().unwrap().first().is_some_and(|words| words[..10] == [0, 3, 0, 1, 255, 0, 0, 0, 0, 1]));
    assert!(text(&states)[1].starts_with("PUT /api/v1/leaf/effects") && text(&states)[1].contains("extControl"));
    devices[2].direct.as_ref().unwrap().turn_off();
    wait_for("the panels are off", &|| text(&states).last().unwrap().ends_with(r#"{"on":{"value":false}}"#));
}

#[test]
fn yeelight_and_kasa_get_their_colors() {
    let _turn = TURN.lock().unwrap_or_else(|broken| broken.into_inner());
    let (yeelight, kasa) = (on_this_pc(73), on_this_pc(74));
    let about = format!("HTTP/1.1 200 OK\r\nLocation: yeelight://{yeelight}:55443\r\nid: 0x1\r\nmodel: color\r\nsupport: set_scene set_rgb\r\nname: \r\n");
    listen(yeelight, 1982, move |_| Some((about.clone().into_bytes(), None)));
    let info = kasa::tests::answer(json!({ "alias": "Shelf", "deviceId": "80", "is_color": 1 }));
    listen(kasa, 9999, move |_| Some((info.clone(), None)));
    // Both take their colors over a normal connection.
    let told = |ip, port| {
        let (lines, log) = (TcpListener::bind((ip, port)).unwrap(), Log::default());
        let heard = log.clone();
        std::thread::spawn(move || {
            for line in lines.incoming() {
                let (mut line, mut space) = (line.unwrap(), [0; 2048]);
                while let Ok(length @ 1..) = line.read(&mut space) {
                    heard.lock().unwrap().push(space[..length].to_vec());
                    let _ = line.write_all(b"\0\0\0\0");
                }
            }
        });
        log
    };
    let (yeelight_log, kasa_log) = (told(yeelight, 55443), told(kasa, 9999));

    let (lights, _) = look_around(&reach(vec![yeelight, kasa], "plain"), &[]);
    let mut names: Vec<_> = lights.iter().map(|light| light.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["Shelf", "Yeelight"]);
    let devices: Vec<Device> = lights.into_iter().map(|light| light.clone().describe(light.address())).collect();
    for color in [Rgb::hex(0xFF0000), Rgb::BLACK] {
        for device in &devices {
            device.direct.as_ref().unwrap().play(vec![color]);
        }
        let last = |log: &Log| log.lock().unwrap().last().cloned().unwrap_or_default();
        let is_on = color != Rgb::BLACK;
        wait_for("Yeelight gets it", &|| json_of(&last(&yeelight_log))["method"] == if is_on { "set_scene" } else { "set_power" });
        wait_for("Kasa gets it", &|| {
            let words = last(&kasa_log);
            words.len() > 4 && kasa::tests::read(&words[4..])["smartlife.iot.smartbulb.lightingservice"]["transition_light_state"]["on_off"] == is_on as i32
        });
    }
}

#[test]
fn switching_it_off_lets_go_of_the_lights() {
    let _turn = TURN.lock().unwrap_or_else(|broken| broken.into_inner());
    let ip = on_this_pc(41);
    pretend_wiz(ip, "ESP01_SHRGB1C_31");
    let (found, calls) = (Arc::new(Mutex::new(vec![])), Arc::new(AtomicUsize::new(0)));
    let (keep, stop) = channel();
    let (lights, counter) = (found.clone(), calls.clone());
    let reach = reach(vec![ip], "off");
    let searching = std::thread::spawn(move || search(&reach, &lights, &Mutex::default(), &stop, &|| _ = counter.fetch_add(1, Relaxed)));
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
    let reach = Reach { from: vec![], only: None, keys: Keys(PathBuf::new()) };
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
    assert!(is_same("IP: 192.168.1.5", "hue 192.168.1.5 12"));
    assert!(!is_same("", "wiz 192.168.1.5") && !is_same("HID: something", r"\\?\hid#vid_1e7d&pid_2d00"));
    assert_eq!(tidy("Desk\u{7}\r\n strip  "), "Desk strip");
}

#[test]
fn a_look_reaches_a_strip_light_by_light() {
    let light = Light { positions: crate::lighting::stream::in_a_line(10), port: 21324, ..Light::new(Brand::Wled, on_this_pc(51)) };
    let device = light.clone().describe(light.address());
    device.set_look(Look::new(Effect::Rainbow, Rgb::WHITE), true, false, None);
    let shown = device.shown();
    let colors: Vec<Rgb> = device.positions.iter().map(|(x, y)| shown.at(*x, *y)).collect();
    assert!(colors.windows(2).all(|two| two[0] != two[1]), "{colors:?}");
}
