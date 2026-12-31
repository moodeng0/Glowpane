//! Light strips, panels and bulbs on your own Wi-Fi. This only runs if you switch it on in the settings. It asks everything on the network "are you a light?" and talks to the ones that say yes. Nothing goes
//! out to the internet.

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::os::windows::io::AsRawSocket;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Networking::WinSock::{IP_MULTICAST_IF, IPPROTO_IP, SOCKET, setsockopt};

use super::device::{Describe, Device};
use super::notes::note;
use crate::{settings, system};

mod govee;
mod hue;
mod kasa;
mod lifx;
mod nanoleaf;
mod wiz;
mod wled;
mod yeelight;

const PRETEND_PORT: u16 = 15353;
/// How long to wait for a light to answer.
const PATIENCE: Duration = Duration::from_millis(1500);

/// A light that answered.
#[derive(Clone, Debug, PartialEq)]
struct Light {
    brand: Brand,
    ip: Ipv4Addr,
    /// The light's own number, which stays the same when its address changes.
    id: String,
    name: String,
    /// Where each of its lights sits. Just one if they all show the same color.
    positions: Vec<(f64, f64)>,
    /// Which port takes live colors, for the brands where that can be changed.
    port: u16,
    /// What it wants to hear before it listens, for the brands with a button to press.
    secret: String,
    /// The number of each panel, or of the lamp on its bridge.
    parts: Vec<u16>,
    is_strip: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Brand {
    Wled,
    Govee,
    Lifx,
    Wiz,
    Hue,
    Nanoleaf,
    Yeelight,
    Kasa,
}

/// Its button has to be pressed before it tells us anything.
#[derive(Debug, PartialEq)]
struct WantsButton;

impl Light {
    /// One light, with the rest still to fill in.
    fn new(brand: Brand, ip: Ipv4Addr) -> Light {
        Light { brand, ip, id: String::new(), name: String::new(), positions: vec![(0.5, 0.5)], port: 0, secret: String::new(), parts: vec![], is_strip: false }
    }

    fn address(&self) -> String {
        let address = format!("{:?} {}", self.brand, self.ip).to_lowercase();
        // A bridge has several lamps at one address.
        if self.brand == Brand::Hue { format!("{address} {}", self.parts[0]) } else { address }
    }

    fn describe(self, address: String) -> Device {
        let key = format!("{:?} {}", self.brand, self.id);
        let mut device = match self.brand {
            Brand::Wled => wled::describe(self, address),
            Brand::Govee => govee::describe(self, address),
            Brand::Lifx => lifx::describe(self, address),
            Brand::Wiz => wiz::describe(self, address),
            Brand::Hue => hue::describe(self, address),
            Brand::Nanoleaf => nanoleaf::describe(self, address),
            Brand::Yeelight => yeelight::describe(self, address),
            Brand::Kasa => kasa::describe(self, address),
        };
        device.key = key;
        device
    }
}

/// True if OpenRGB's `location` is the same light as our `address`.
pub fn is_same(location: &str, address: &str) -> bool {
    let ip = address.split(' ').nth(1).filter(|ip| ip.parse::<Ipv4Addr>().is_ok());
    ip.is_some_and(|ip| location.split([' ', ':', ',']).any(|word| word == ip))
}

/// True for lamps that may be anywhere in your home, and not just around the PC.
pub fn is_all_over_the_house(address: &str) -> bool {
    address.starts_with("hue ")
}

// ---- What lights gave us when their button was pressed ----

/// One file, with a list for each brand.
struct Keys(PathBuf);

impl Keys {
    fn all(&self) -> BTreeMap<String, Vec<String>> {
        std::fs::read(&self.0).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
    }

    fn of(&self, brand: Brand) -> Vec<String> {
        let mut keys = self.all().remove(&format!("{brand:?}")).unwrap_or_default();
        keys.retain(|key| is_key(key));
        keys
    }

    /// False if it isn't a real key. Not being able to save one only means pressing the button again another time.
    fn add(&self, brand: Brand, key: &str) -> bool {
        if !is_key(key) {
            return false;
        }
        static TURN: Mutex<()> = Mutex::new(());
        let _turn = TURN.lock();
        let mut all = self.all();
        all.entry(format!("{brand:?}")).or_default().push(key.into());
        if let (Some(folder), Ok(text)) = (self.0.parent(), serde_json::to_string_pretty(&all)) {
            let _ = std::fs::create_dir_all(folder);
            let _ = std::fs::write(&self.0, text);
        }
        true
    }
}

// Keys go in web addresses, so nothing else may be in there.
fn is_key(key: &str) -> bool {
    (1..=200).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

// ---- Looking for lights ----

/// Looks for lights every minute, for as long as it's switched on.
#[derive(Default)]
pub struct Finder {
    found: Arc<Mutex<Vec<Light>>>,
    /// The ones we can only use after you press their button.
    waiting: Arc<Mutex<Vec<Brand>>>,
    /// Letting go of this stops the search.
    searching: Mutex<Option<Sender<()>>>,
}

impl Finder {
    /// `tell` runs on the search's own thread when the list changes.
    pub fn set_on(&self, on: bool, tell: impl Fn() + Send + 'static) {
        let mut searching = self.searching.lock().unwrap();
        if searching.is_some() == on {
            return;
        }
        *searching = None;
        if !on {
            self.found.lock().unwrap().clear();
            self.waiting.lock().unwrap().clear();
            tell();
            return;
        }
        let (keep, stop) = channel();
        let (found, waiting) = (self.found.clone(), self.waiting.clone());
        let search = move || search(&Reach::usual(), &found, &waiting, &stop, &tell);
        if std::thread::Builder::new().name("wifi".into()).stack_size(512 * 1024).spawn(search).is_ok() {
            *searching = Some(keep);
        }
    }

    /// What you have to do before it can use a light it found.
    pub fn hint(&self) -> Option<&'static str> {
        match self.waiting.lock().unwrap().first()? {
            Brand::Hue => Some("Press the button on your Hue bridge to add its lamps"),
            _ => Some("Hold the power button on your Nanoleaf for 7 seconds to add it"),
        }
    }

    pub fn lights(&self) -> Vec<(String, Describe)> {
        let lights = self.found.lock().unwrap().clone();
        lights.into_iter().map(|light| (light.address(), Box::new(move |address| light.describe(address)) as Describe)).collect()
    }
}

fn search(reach: &Reach, found: &Mutex<Vec<Light>>, waiting: &Mutex<Vec<Brand>>, stop: &Receiver<()>, tell: &dyn Fn()) {
    const MISSES: u32 = 3; // messages get lost, so one quiet search doesn't mean it's gone
    const ASKS: u32 = 40; // about five minutes, in case you never want to add them
    let mut misses: Vec<(String, u32)> = vec![];
    for round in 0.. {
        let before = found.lock().unwrap().clone();
        let (seen, mut unpressed) = look_around(reach, &before);
        let mut now = seen.clone();
        misses.retain(|(address, _)| !seen.iter().any(|light| light.address() == *address));
        for light in &before {
            // A light that moved to a new address is the same light.
            if seen.iter().any(|other| other.address() == light.address() || (other.brand, &other.id) == (light.brand, &light.id)) {
                continue;
            }
            let place = misses.iter().position(|(address, _)| *address == light.address()).unwrap_or_else(|| {
                misses.push((light.address(), 0));
                misses.len() - 1
            });
            misses[place].1 += 1;
            if misses[place].1 < MISSES {
                now.push(light.clone());
            }
        }
        now.sort_by_key(|light| (light.address(), light.id.clone()));
        if stop.try_recv() == Err(std::sync::mpsc::TryRecvError::Disconnected) {
            return;
        }
        if round >= ASKS {
            unpressed.clear();
        }
        let is_waiting = !unpressed.is_empty();
        *waiting.lock().unwrap() = unpressed;
        if now != before {
            note(format!("Wi-Fi lights: {} before, {} now", before.len(), now.len()));
            *found.lock().unwrap() = now;
            tell();
        }
        let wait = Duration::from_secs(if is_waiting { 5 } else if round < 2 { 10 } else { 60 });
        if !matches!(stop.recv_timeout(wait), Err(RecvTimeoutError::Timeout)) {
            return;
        }
    }
}

/// Where to ask. On a real network that's one message to everybody. Tests ask a few pretend lights on this PC.
struct Reach {
    from: Vec<Ipv4Addr>,
    /// `None` is everybody.
    only: Option<Vec<Ipv4Addr>>,
    keys: Keys,
}

impl Reach {
    fn usual() -> Reach {
        let keys = Keys(settings::lights_file());
        match system::test_mode() {
            Some(test) => Reach { from: vec![Ipv4Addr::LOCALHOST], only: Some(test.wifi.clone()), keys },
            None => Reach { from: own_addresses(), only: None, keys },
        }
    }

    fn targets(&self, group: Option<Ipv4Addr>, port: u16) -> Vec<SocketAddrV4> {
        let everybody = || group.into_iter().chain([Ipv4Addr::BROADCAST]).collect();
        // Windows keeps port 5353 for itself, so a pretend light can't use it.
        let port = if self.only.is_some() && port == 5353 { PRETEND_PORT } else { port };
        self.only.clone().unwrap_or_else(everybody).into_iter().map(|ip| SocketAddrV4::new(ip, port)).collect()
    }

    /// Only lights on your own network, never something further away.
    fn allows(&self, ip: Ipv4Addr) -> bool {
        self.only.as_ref().map_or(ip.is_private() || ip.is_link_local(), |only| only.contains(&ip))
    }
}

/// This PC's addresses on each network it's connected to.
fn own_addresses() -> Vec<Ipv4Addr> {
    // To Windows, no name at all means this PC.
    let all = ("", 0).to_socket_addrs().map(Iterator::collect::<Vec<_>>).unwrap_or_default();
    let mut own: Vec<Ipv4Addr> = all.iter().filter_map(|address| if let IpAddr::V4(ip) = address.ip() { Some(ip) } else { None }).collect();
    own.retain(|ip| ip.is_private());
    own.sort();
    own.dedup();
    own
}

/// A question for everybody, and the port the answer comes back to (0 is any).
struct Question {
    brand: Brand,
    words: Vec<u8>,
    group: Option<Ipv4Addr>,
    port: u16,
    answer_port: u16,
}

/// "Who has this kind of name?", in the way devices look each other up on a home network (mDNS).
fn look_up(brand: Brand, name: &[u8]) -> Question {
    let mut words = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0]; // one question
    words.extend(name);
    words.extend(b"\x04_tcp\x05local\x00");
    words.extend([0, 12, 0x80, 1]); // "which devices are there", and answer only me
    Question { brand, words, group: Some(Ipv4Addr::new(224, 0, 0, 251)), port: 5353, answer_port: 0 }
}

fn open(from: Ipv4Addr, port: u16) -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind((from, port))?;
    socket.set_broadcast(true)?;
    socket.set_read_timeout(Some(Duration::from_millis(10)))?;
    // Messages for a group would go out on just one of this PC's networks otherwise.
    unsafe { setsockopt(SOCKET(socket.as_raw_socket() as usize), IPPROTO_IP.0, IP_MULTICAST_IF, Some(&from.octets())) };
    Ok(socket)
}

/// Gives back the lights, and the brands that want their button pressed first.
fn look_around(reach: &Reach, before: &[Light]) -> (Vec<Light>, Vec<Brand>) {
    let questions = [
        wled::question(),
        govee::question(),
        lifx::question(),
        wiz::question(),
        hue::question(),
        nanoleaf::question(),
        yeelight::question(),
        kasa::question(),
    ];
    let mut lines = vec![];
    for from in &reach.from {
        for question in &questions {
            match open(*from, question.answer_port) {
                Ok(socket) => lines.push((question, socket)),
                Err(problem) => note(format!("Can't look for {:?} lights: {}", question.brand, system::explain(&problem))),
            }
        }
    }
    let ask = || {
        for (question, socket) in &lines {
            for to in reach.targets(question.group, question.port) {
                let _ = socket.send_to(&question.words, to);
            }
        }
    };
    ask();
    let started = Instant::now();
    let mut has_asked_again = false;
    let mut answers: Vec<(Brand, Ipv4Addr, Vec<u8>)> = vec![];
    let mut space = [0; 2048];
    while started.elapsed() < PATIENCE && !lines.is_empty() {
        if !has_asked_again && started.elapsed() > PATIENCE / 3 {
            has_asked_again = true;
            ask();
        }
        for (question, socket) in &lines {
            while let Ok((length, SocketAddr::V4(from))) = socket.recv_from(&mut space) {
                let ip = *from.ip();
                if reach.allows(ip) && !answers.iter().any(|(brand, known, _)| (*brand, *known) == (question.brand, ip)) {
                    answers.push((question.brand, ip, space[..length].to_vec()));
                }
            }
        }
    }
    drop(lines);

    const MOST: usize = 64; // more than any home has
    answers.truncate(MOST);
    let learn = |(brand, ip, answer): (Brand, Ipv4Addr, Vec<u8>)| {
        // Ones we know already don't need asking again.
        let known: Vec<Light> = before.iter().filter(|light| (light.brand, light.ip) == (brand, ip)).cloned().collect();
        if !known.is_empty() {
            return Ok(known);
        }
        let one = |light: Option<Light>| Ok(light.into_iter().collect());
        let learned = match brand {
            Brand::Wled => one(wled::learn(ip, &answer)),
            Brand::Govee => one(govee::learn(ip, &answer)),
            Brand::Lifx => one(lifx::learn(ip, &answer)),
            Brand::Wiz => one(wiz::learn(ip, &answer)),
            Brand::Hue => hue::learn(ip, &answer, &reach.keys),
            Brand::Nanoleaf => nanoleaf::learn(ip, &answer, &reach.keys),
            Brand::Yeelight => one(yeelight::learn(ip, &answer)),
            Brand::Kasa => one(kasa::learn(ip, &answer)),
        };
        learned.map_err(|WantsButton| brand)
    };
    let (mut lights, mut unpressed) = (vec![], vec![]);
    // All at the same time, so a slow one doesn't hold up the others.
    std::thread::scope(|threads| {
        let learning: Vec<_> = answers.into_iter().map(|answer| threads.spawn(|| learn(answer))).collect();
        for learned in learning {
            match learned.join() {
                Ok(Ok(learned)) => lights.extend(learned),
                Ok(Err(brand)) => unpressed.push(brand),
                Err(_) => {}
            }
        }
    });
    lights.truncate(MOST);
    (lights, unpressed)
}

/// A line to one light.
fn connect(ip: Ipv4Addr, port: u16) -> io::Result<UdpSocket> {
    let from = if ip.is_loopback() { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
    let socket = UdpSocket::bind((from, 0))?;
    socket.connect((ip, port))?;
    socket.set_read_timeout(Some(Duration::from_millis(400)))?;
    Ok(socket)
}

/// Asks one light something, up to three times, until `read` can use the answer.
fn ask<T>(ip: Ipv4Addr, port: u16, words: &[u8], read: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
    let socket = connect(ip, port).ok()?;
    let mut space = [0; 2048];
    for _ in 0..3 {
        socket.send(words).ok()?;
        while let Ok(length) = socket.recv(&mut space) {
            if let Some(answer) = read(&space[..length]) {
                return Some(answer);
            }
        }
    }
    None
}

/// A name from the network, made safe to show.
fn tidy(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(40).collect::<String>().trim().to_string()
}

#[cfg(test)]
mod tests;
