//! Keyboards that work with the VIA app, which are hundreds of models from lots of brands. Glowpane talks to them
//! directly, and one color covers the whole keyboard.
//!
//! VIA is part of QMK, the free software inside these keyboards (quantum/via.h). Messages are 32 bytes, after a 0
//! that Windows wants in front, and the keyboard sends each one back with the answer filled in. Colors only last
//! until the keyboard is unplugged. Never send 06, 0A or 0B: those erase keys or stop the keyboard from working.

use std::time::{Duration, Instant};

use super::device::{Describe, Device, Kind};
use super::effects::{Rgb, to_hsv};
use super::stream::{Lights, Stream, describe};
use super::usb::{self, Line};

/// The part of the keyboard that takes these messages.
const PURPOSE: (u16, u16) = (0xFF60, 0x61);

const GET_VERSION: u8 = 0x01;
const SET: u8 = 0x07;
const GET: u8 = 0x08;

const BRIGHTNESS: usize = 0;
const EFFECT: usize = 1;
const COLOR: usize = 2;
/// The effect that's one steady color. It has the same number on every keyboard.
const STEADY: u8 = 1;

/// One set of lights on a keyboard, and how to say brightness, effect and color to it.
type Part = [&'static [u8]; 3];
const KEYS: Part = [&[3, 1], &[3, 2], &[3, 4]];
const GLOW: Part = [&[2, 1], &[2, 2], &[2, 4]];
/// Before version 11 there was only one set.
const OLD: Part = [&[0x80], &[0x81], &[0x83]];

type Message = [u8; 65];

fn message(what: u8, about: &[u8], values: &[u8]) -> Message {
    let mut message = [0; 65];
    let words = [&[what], about, values].concat();
    message[1..=words.len()].copy_from_slice(&words);
    message
}

/// Sends a question and waits for the answer. `None` if it didn't understand.
fn ask(line: &Line, what: u8, about: &[u8]) -> Option<Message> {
    const LONG: Duration = Duration::from_millis(250);
    line.write(&message(what, about, &[]), LONG).ok()?;
    let started = Instant::now();
    while started.elapsed() < LONG {
        let answer = line.read(LONG.saturating_sub(started.elapsed())).ok()?;
        if answer[1] == 0xFF {
            return None;
        }
        if answer[1] == what && answer[2..].starts_with(about) {
            return Some(answer);
        }
    }
    None
}

/// The sets of lights that can change color.
fn parts(ask: impl Fn(u8, &[u8]) -> Option<Message>) -> Vec<Part> {
    let Some(answer) = ask(GET_VERSION, &[]) else { return vec![] };
    let choices: &[Part] = match u16::from_be_bytes([answer[2], answer[3]]) {
        9 | 10 => &[OLD],
        11..=20 => &[KEYS, GLOW],
        _ => return vec![], // some other keyboard that happens to use the same part
    };
    choices.iter().filter(|part| ask(GET, part[EFFECT]).is_some() && ask(GET, part[COLOR]).is_some()).copied().collect()
}

struct Keyboard {
    address: String,
    parts: Vec<Part>,
    line: Option<Line>,
    /// What each set of lights has already.
    sent: Vec<Option<[u8; 3]>>,
}

// Hue, strength and brightness the way the keyboard counts them, from 0 to 255.
fn in_bytes(color: Rgb) -> [u8; 3] {
    let (hue, strength, brightness) = to_hsv(color);
    [((hue / 360.0 * 256.0).round() as u32 % 256) as u8, (strength * 255.0).round() as u8, (brightness * 255.0).round() as u8]
}

/// What to say to change a set of lights from `before` to `now`.
fn changes(part: &Part, before: Option<[u8; 3]>, now: [u8; 3]) -> Vec<Message> {
    let mut messages = vec![];
    if before.is_none() {
        messages.push(message(SET, part[EFFECT], &[STEADY]));
    }
    if before.is_none_or(|before| before[..2] != now[..2]) {
        messages.push(message(SET, part[COLOR], &now[..2]));
    }
    if before.is_none_or(|before| before[2] != now[2]) {
        messages.push(message(SET, part[BRIGHTNESS], &now[2..]));
    }
    messages
}

impl Lights for Keyboard {
    const GAP: Duration = Duration::from_millis(40);

    fn paint(&mut self, colors: &[Rgb]) -> bool {
        // Without any brightness the color doesn't matter, so leave it.
        let wanted = |(color, sent): (&Rgb, &Option<[u8; 3]>)| match (in_bytes(*color), *sent) {
            ([_, _, 0], Some([hue, strength, _])) => [hue, strength, 0],
            (now, _) => now,
        };
        let wanted: Vec<[u8; 3]> = colors.iter().zip(&self.sent).map(wanted).collect();
        let is_repeat = self.sent.iter().zip(&wanted).all(|(sent, now)| *sent == Some(*now));
        if self.line.is_none() || is_repeat {
            self.sent = vec![None; self.parts.len()]; // it may have been asleep, so say everything again
        }
        if self.line.is_none() {
            self.line = Line::open(&self.address).ok();
        }
        let Some(line) = &self.line else { return false };
        for ((part, sent), now) in self.parts.iter().zip(&mut self.sent).zip(wanted) {
            for message in changes(part, *sent, now) {
                if line.write_quietly(&message, Duration::from_millis(500)).is_err() {
                    self.line = None;
                    return false;
                }
            }
            *sent = Some(now);
        }
        true
    }
}

pub fn find(known: &[&str]) -> Vec<(String, Describe)> {
    let mut found = usb::search(&[], known, |_, line| line.purpose == PURPOSE);
    found.retain(|address| known.contains(&address.as_str()) || !parts_of(address).is_empty());
    found.into_iter().map(|address| (address, Box::new(connect) as Describe)).collect()
}

fn parts_of(address: &str) -> Vec<Part> {
    Line::open(address).map_or(vec![], |line| parts(|what, about| ask(&line, what, about)))
}

fn connect(address: String) -> Device {
    let parts = parts_of(&address);
    let name = usb::look_at(&address).and_then(|line| line.product()).unwrap_or("Keyboard".into());
    let positions = vec![(0.5, 0.5); parts.len().max(1)];
    let to = address.clone();
    let start = move || Keyboard { address: to, sent: vec![None; parts.len()], parts, line: None };
    describe(name, Kind::Keyboard, positions, Stream::start(address, start))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A pretend keyboard. `has` is what it can tell us about.
    fn pretend(version: u16, has: &'static [&'static [u8]]) -> impl Fn(u8, &[u8]) -> Option<Message> {
        move |what, about| match what {
            GET_VERSION => Some(message(what, &version.to_be_bytes(), &[])),
            GET => has.contains(&about).then(|| message(what, about, &[1])),
            _ => panic!("it should only ask questions, not {what}"),
        }
    }

    #[test]
    fn it_finds_out_which_lights_a_keyboard_has() {
        assert_eq!(parts(pretend(12, &[&[3, 2], &[3, 4], &[2, 2], &[2, 4]])), [KEYS, GLOW]);
        assert_eq!(parts(pretend(12, &[&[2, 2], &[2, 4]])), [GLOW]);
        assert_eq!(parts(pretend(9, &[&[0x81], &[0x83]])), [OLD]);
        assert!(parts(pretend(12, &[&[1, 2]])).is_empty(), "one color of light only");
        assert!(parts(pretend(0x0B00, &[&[3, 2], &[3, 4]])).is_empty(), "not a VIA keyboard");
        assert!(parts(|_, _| None).is_empty());
    }

    #[test]
    fn it_only_says_what_changed() {
        let short = |messages: Vec<Message>| messages.iter().map(|m| m[1..7].to_vec()).collect::<Vec<_>>();
        let red = in_bytes(Rgb::hex(0xFF0000));
        assert_eq!(red, [0, 255, 255]);
        assert_eq!(short(changes(&KEYS, None, red)), [[7, 3, 2, 1, 0, 0], [7, 3, 4, 0, 255, 0], [7, 3, 1, 255, 0, 0]]);
        assert_eq!(short(changes(&OLD, None, red)), [[7, 0x81, 1, 0, 0, 0], [7, 0x83, 0, 255, 0, 0], [7, 0x80, 255, 0, 0, 0]]);
        assert!(changes(&KEYS, Some(red), red).is_empty());
        assert_eq!(short(changes(&KEYS, Some(red), [0, 255, 9])), [[7, 3, 1, 9, 0, 0]]);
        assert_eq!(short(changes(&KEYS, Some(red), [0, 255, 0])), [[7, 3, 1, 0, 0, 0]]);
    }

    #[test]
    fn dangerous_messages_are_never_sent() {
        let sent = RefCell::new(vec![]);
        let answer = pretend(12, &[&[3, 2], &[3, 4], &[2, 2], &[2, 4]]);
        let parts = parts(|what, about| {
            sent.borrow_mut().push(what);
            answer(what, about)
        });
        let mut sent = sent.into_inner();
        for part in parts {
            for hue in 0..360 {
                let color = super::super::effects::from_hsv(hue as f64, 1.0, hue as f64 / 359.0);
                sent.extend(changes(&part, None, in_bytes(color)).iter().map(|message| message[1]));
            }
        }
        assert!(sent.iter().all(|what| [GET_VERSION, GET, SET].contains(what)));
    }
}
