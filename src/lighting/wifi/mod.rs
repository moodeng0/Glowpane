//! Light strips and bulbs on your own Wi-Fi: WLED, Govee, LIFX and WiZ. This only runs if you switch it on in the
//! settings. It asks everything on the network "are you a light?" and talks to the ones that say yes. Nothing goes
//! out to the internet.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::os::windows::io::AsRawSocket;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Networking::WinSock::{IP_MULTICAST_IF, IPPROTO_IP, SOCKET, setsockopt};

use super::device::{Describe, Device};
use super::notes::note;
use crate::system;

mod govee;
mod lifx;
mod wiz;
mod wled;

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
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Brand {
    Wled,
    Govee,
    Lifx,
    Wiz,
}

impl Light {
    fn address(&self) -> String {
        format!("{:?} {}", self.brand, self.ip).to_lowercase()
    }

    fn describe(self, address: String) -> Device {
        let key = format!("{:?} {}", self.brand, self.id);
        let mut device = match self.brand {
            Brand::Wled => wled::describe(self, address),
            Brand::Govee => govee::describe(self, address),
            Brand::Lifx => lifx::describe(self, address),
            Brand::Wiz => wiz::describe(self, address),
        };
        device.key = key;
        device
    }
}

/// True if OpenRGB's `location` is the same light as our `address`.
pub fn is_same(location: &str, address: &str) -> bool {
    let ip = address.split_once(' ').map(|(_, ip)| ip).filter(|ip| ip.parse::<Ipv4Addr>().is_ok());
    ip.is_some_and(|ip| location.split([' ', ':', ',']).any(|word| word == ip))
}

// ---- Looking for lights ----

/// Looks for lights every minute, for as long as it's switched on.
#[derive(Default)]
pub struct Finder {
    found: Arc<Mutex<Vec<Light>>>,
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
            tell();
            return;
        }
        let (keep, stop) = channel();
        let found = self.found.clone();
        let search = move || search(&Reach::usual(), &found, &stop, &tell);
        if std::thread::Builder::new().name("wifi".into()).stack_size(512 * 1024).spawn(search).is_ok() {
            *searching = Some(keep);
        }
    }

    pub fn lights(&self) -> Vec<(String, Describe)> {
        let lights = self.found.lock().unwrap().clone();
        lights.into_iter().map(|light| (light.address(), Box::new(move |address| light.describe(address)) as Describe)).collect()
    }
}

fn search(reach: &Reach, found: &Mutex<Vec<Light>>, stop: &Receiver<()>, tell: &dyn Fn()) {
    const MISSES: u32 = 3; // messages get lost, so one quiet search doesn't mean it's gone
    let mut misses: Vec<(String, u32)> = vec![];
    for round in 0.. {
        let before = found.lock().unwrap().clone();
        let seen = look_around(reach, &before);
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
        if now != before {
            note(format!("Wi-Fi lights: {} before, {} now", before.len(), now.len()));
            *found.lock().unwrap() = now;
            tell();
        }
        let wait = Duration::from_secs(if round < 2 { 10 } else { 60 });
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
}

impl Reach {
    fn usual() -> Reach {
        match system::test_mode() {
            Some(test) => Reach { from: vec![Ipv4Addr::LOCALHOST], only: Some(test.wifi.clone()) },
            None => Reach { from: own_addresses(), only: None },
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

fn open(from: Ipv4Addr, port: u16) -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind((from, port))?;
    socket.set_broadcast(true)?;
    socket.set_read_timeout(Some(Duration::from_millis(10)))?;
    // Messages for a group would go out on just one of this PC's networks otherwise.
    unsafe { setsockopt(SOCKET(socket.as_raw_socket() as usize), IPPROTO_IP.0, IP_MULTICAST_IF, Some(&from.octets())) };
    Ok(socket)
}

fn look_around(reach: &Reach, before: &[Light]) -> Vec<Light> {
    let questions = [wled::question(), govee::question(), lifx::question(), wiz::question()];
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
        if let Some(known) = before.iter().find(|light| (light.brand, light.ip) == (brand, ip)) {
            return Some(known.clone());
        }
        match brand {
            Brand::Wled => wled::learn(ip, &answer),
            Brand::Govee => govee::learn(ip, &answer),
            Brand::Lifx => lifx::learn(ip, &answer),
            Brand::Wiz => wiz::learn(ip, &answer),
        }
    };
    answers.into_iter().filter_map(learn).collect()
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
