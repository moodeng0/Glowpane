//! Two Roccat mice that save every color: the Kone EMP and the Kova from 2016.
//!
//! The color is part of the mouse's profile, next to its speed settings. So we read the profile, change only the
//! bytes for the lights, and send it back. If anything about the profile looks odd, nothing is sent at all. It's
//! also only sent when you've finished choosing and something really changed, because saving wears out the memory.
//!
//! The layouts come from libratbag (the Kone EMP) and OpenRGB (the Kova).

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use super::device::{Device, Direct, Kind, Mode, Zone};
use super::effects::{Effect, Look, Rgb, dim};
use super::notes::note;
use super::usb::Line;

/// Says which profile the next messages are about, and answers whether the mouse is ready.
const CONTROL: u8 = 0x04;
const ACTIVE_PROFILE: u8 = 0x05;
const PROFILE: u8 = 0x06;
/// Asks for the part of the profile with the lights, and not the one with the buttons.
const SETTINGS: u8 = 0x80;

/// Where things are in the profile. The last two bytes are all the others added up.
#[derive(Debug, PartialEq)]
struct Layout {
    length: usize,
    /// One bit for each light that's on, and one for each that has its own color.
    switches: usize,
    lights_on: u8,
    own_colors: u8,
    /// Followed by the effect and its speed.
    flow: usize,
    /// Where each light starts: one of the mouse's fixed colors, then red, green and blue.
    lights: &'static [usize],
    no_fixed_color: u8,
}

const KONE_EMP: Layout =
    Layout { length: 41, switches: 19, lights_on: 0x0F, own_colors: 0xF0, flow: 20, lights: &[23, 27, 31, 35], no_fixed_color: 0x1E };
const KOVA: Layout = Layout { length: 28, switches: 14, lights_on: 0x03, own_colors: 0x30, flow: 15, lights: &[18, 22], no_fixed_color: 0 };

const STILL: u8 = 1;
const BREATHING: u8 = 3;

#[derive(Clone, Debug, PartialEq)]
struct Wanted {
    effect: u8,
    /// From 1 to 3.
    speed: u8,
    /// `None` means off.
    color: Option<Rgb>,
}

impl Wanted {
    fn new(look: &Look) -> Wanted {
        let color = dim(look.color, look.brightness);
        let effect = if look.effect == Effect::Breathing { BREATHING } else { STILL };
        Wanted { effect, speed: 1 + (look.speed * 2.0).round() as u8, color: Some(color).filter(|color| *color != Rgb::BLACK) }
    }
}

fn sum(bytes: &[u8]) -> [u8; 2] {
    bytes.iter().fold(0u16, |sum, byte| sum.wrapping_add(*byte as u16)).to_le_bytes()
}

/// The same profile with other lights. `None` if this isn't a whole profile, because then we'd better not touch it.
fn change(layout: &Layout, profile: &[u8], number: u8, wanted: &Wanted) -> Option<Vec<u8>> {
    let end = layout.length - 2;
    if profile.len() != layout.length || profile[..3] != [PROFILE, layout.length as u8, number] || profile[end..] != sum(&profile[..end]) {
        return None;
    }
    let mut new = profile.to_vec();
    match wanted.color {
        None => new[layout.switches] &= !layout.lights_on,
        Some(color) => {
            new[layout.switches] |= layout.lights_on | layout.own_colors;
            (new[layout.flow], new[layout.flow + 1]) = (0, wanted.effect);
            if wanted.effect == BREATHING {
                new[layout.flow + 2] = wanted.speed;
            }
            for light in layout.lights {
                new[*light..light + 4].copy_from_slice(&[layout.no_fixed_color, color.r, color.g, color.b]);
            }
        }
    }
    let check = sum(&new[..end]);
    new[end..].copy_from_slice(&check);
    Some(new)
}

/// The messages we need, so a test can pretend to be a mouse.
trait Talk {
    fn send(&self, message: &[u8]) -> bool;
    fn fetch(&self, report: u8, length: usize) -> Option<Vec<u8>>;
}

impl Talk for Line {
    fn send(&self, message: &[u8]) -> bool {
        self.send_numbered(message).is_ok()
    }

    fn fetch(&self, report: u8, length: usize) -> Option<Vec<u8>> {
        self.fetch_numbered(report, length).ok()
    }
}

// Waits until the mouse has understood the last message.
fn is_ready(mouse: &impl Talk) -> bool {
    const YES: u8 = 1;
    const REFUSED: u8 = 2;
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(50));
        match mouse.fetch(CONTROL, 3).as_deref() {
            Some([_, YES, ..]) => return true,
            Some([_, REFUSED, ..]) => return false,
            _ => {}
        }
    }
    false
}

fn show(mouse: &impl Talk, layout: &Layout, wanted: &Wanted) -> Result<&'static str, &'static str> {
    let number = mouse.fetch(ACTIVE_PROFILE, 3).map(|answer| answer[2]).filter(|number| *number < 5).ok_or("it didn't say which profile it uses")?;
    if !mouse.send(&[CONTROL, number, SETTINGS]) || !is_ready(mouse) {
        return Err("it wasn't ready");
    }
    let old = mouse.fetch(PROFILE, layout.length).ok_or("its profile couldn't be read")?;
    let new = change(layout, &old, number, wanted).ok_or("its profile looks different, so it was left alone")?;
    if new == old {
        return Ok("it had these colors already");
    }
    if !mouse.send(&new) || !is_ready(mouse) {
        return Err("it didn't take the colors");
    }
    Ok("saved")
}

struct Saved {
    address: String,
    wanted: Sender<Wanted>,
}

impl Direct for Saved {
    fn address(&self) -> &str {
        &self.address
    }

    fn show(&self, _: &Device, look: &Look) {
        let _ = self.wanted.send(Wanted::new(look));
    }
}

pub fn describe(address: String, name: String, product: u16) -> Device {
    let layout = if product == 0x2E24 { &KONE_EMP } else { &KOVA };
    let (wanted, inbox) = channel();
    let to = address.clone();
    let _ = std::thread::Builder::new().name("roccat".into()).stack_size(256 * 1024).spawn(move || help(&to, layout, &inbox));
    let mode = |index, name: &str| Mode { index, name: name.into(), flags: Mode::HAS_OWN_COLOR | Mode::SAVES_AUTOMATICALLY, ..Default::default() };
    Device {
        index: u32::MAX, // OpenRGB doesn't have it
        key: name.clone(),
        name,
        location: String::new(),
        kind: Kind::Mouse,
        modes: vec![mode(0, "Static"), mode(1, "Breathing")],
        zones: vec![Zone { index: 0, name: "Mouse".into(), light_count: 1, min: 1, max: 1 }],
        positions: vec![(0.5, 0.5)],
        active_mode: -1,
        first_color: Rgb::BLACK, // we don't know what it shows now
        state: Default::default(),
        direct: Some(Box::new(Saved { address, wanted })),
    }
}

fn help(address: &str, layout: &Layout, inbox: &Receiver<Wanted>) {
    while let Ok(mut wanted) = inbox.recv() {
        // Swarm may be busy with it, so try a few times. Not forever, because it could be saving every time.
        for _ in 0..4 {
            while let Ok(newer) = inbox.try_recv() {
                wanted = newer;
            }
            let result = Line::open_for_features(address).map_err(|_| "it couldn't be opened").and_then(|line| show(&line, layout, &wanted));
            note(format!("Roccat profile: {}", result.unwrap_or_else(|problem| problem)));
            if result.is_ok() {
                break;
            }
            match inbox.recv_timeout(Duration::from_secs(3)) {
                Ok(newer) => wanted = newer,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return, // unplugged
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const RED: Wanted = Wanted { effect: STILL, speed: 2, color: Some(Rgb::hex(0xFF0102)) };

    /// A made-up profile, with every setting different so we'd notice a wrong byte.
    fn profile(layout: &Layout, number: u8) -> Vec<u8> {
        let mut profile: Vec<u8> = (0..layout.length as u8).map(|i| 100 + i).collect();
        profile[..3].copy_from_slice(&[PROFILE, layout.length as u8, number]);
        let end = layout.length - 2;
        let check = sum(&profile[..end]);
        profile[end..].copy_from_slice(&check);
        profile
    }

    #[test]
    fn only_the_lights_change() {
        for (layout, first_light_byte) in [(&KONE_EMP, 19), (&KOVA, 14)] {
            let old = profile(layout, 3);
            for wanted in [RED, Wanted { color: None, ..RED }, Wanted { effect: BREATHING, ..RED }] {
                let new = change(layout, &old, 3, &wanted).unwrap();
                assert_eq!(new[..first_light_byte], old[..first_light_byte], "speed settings and buttons stay the same");
                assert_eq!(new.len(), old.len());
                let end = layout.length - 2;
                assert_eq!(new[end..], sum(&new[..end]));
                assert_ne!(new, old);
                assert_eq!(change(layout, &new, 3, &wanted).unwrap(), new, "nothing to do the second time");
            }
        }
    }

    #[test]
    fn bytes_match_libratbag_and_openrgb() {
        let emp = change(&KONE_EMP, &profile(&KONE_EMP, 0), 0, &RED).unwrap();
        assert_eq!(emp[19..22], [0xFF, 0, STILL]);
        assert_eq!(emp[23..39], [0x1E, 0xFF, 1, 2].repeat(4));
        let off = change(&KONE_EMP, &emp, 0, &Wanted { color: None, ..RED }).unwrap();
        assert_eq!(off[19], 0xF0);
        let kova = change(&KOVA, &profile(&KOVA, 0), 0, &Wanted { effect: BREATHING, ..RED }).unwrap();
        assert_eq!((kova[14] & 0x33, &kova[15..18]), (0x33, &[0, BREATHING, 2][..]));
        assert_eq!(kova[18..26], [0, 0xFF, 1, 2].repeat(2));
    }

    #[test]
    fn a_profile_that_looks_odd_is_left_alone() {
        let good = profile(&KOVA, 2);
        assert!(change(&KOVA, &good, 2, &RED).is_some());
        assert!(change(&KOVA, &good, 1, &RED).is_none(), "another profile");
        assert!(change(&KOVA, &good[..27], 2, &RED).is_none(), "too short");
        assert!(change(&KONE_EMP, &good, 2, &RED).is_none(), "another mouse");
        assert!(change(&KOVA, &[0; 28], 2, &RED).is_none(), "nothing");
        let mut broken = good;
        broken[8] ^= 1;
        assert!(change(&KOVA, &broken, 2, &RED).is_none(), "the sum is wrong");
    }

    struct Pretend {
        profile: RefCell<Vec<u8>>,
        answer: u8,
        sent: RefCell<Vec<Vec<u8>>>,
    }

    impl Pretend {
        fn new(profile: Vec<u8>, answer: u8) -> Pretend {
            Pretend { profile: profile.into(), answer, sent: vec![].into() }
        }

        fn saves(&self) -> usize {
            self.sent.borrow().iter().filter(|message| message[0] == PROFILE).count()
        }
    }

    impl Talk for Pretend {
        fn send(&self, message: &[u8]) -> bool {
            self.sent.borrow_mut().push(message.to_vec());
            if message[0] == PROFILE {
                *self.profile.borrow_mut() = message.to_vec();
            }
            true
        }

        fn fetch(&self, report: u8, length: usize) -> Option<Vec<u8>> {
            let answer = match report {
                CONTROL => vec![CONTROL, self.answer, 0],
                ACTIVE_PROFILE => vec![ACTIVE_PROFILE, 3, 1],
                _ => self.profile.borrow().clone(),
            };
            Some(answer[..length].to_vec())
        }
    }

    #[test]
    fn it_saves_once_and_only_in_the_profile_thats_in_use() {
        let mouse = Pretend::new(profile(&KONE_EMP, 1), 1);
        assert_eq!(show(&mouse, &KONE_EMP, &RED), Ok("saved"));
        assert_eq!(mouse.sent.borrow()[0], [CONTROL, 1, SETTINGS]);
        assert_eq!((mouse.sent.borrow().len(), mouse.sent.borrow()[1][2]), (2, 1));
        assert_eq!(show(&mouse, &KONE_EMP, &RED), Ok("it had these colors already"));
        assert_eq!(mouse.saves(), 1);
    }

    #[test]
    fn it_never_saves_when_something_is_wrong() {
        for mouse in [Pretend::new(profile(&KONE_EMP, 1), 2), Pretend::new(profile(&KONE_EMP, 0), 1), Pretend::new(vec![0; 41], 1)] {
            assert!(show(&mouse, &KONE_EMP, &RED).is_err());
            assert_eq!(mouse.saves(), 0);
        }
    }

    #[test]
    fn effects_it_doesnt_have_become_one_color() {
        let device = describe("nothing".into(), "Roccat Kova".into(), 0x2CEE);
        assert!(!device.has_live_colors() && device.can_show(Effect::Solid) && device.can_show(Effect::Breathing));
        let rainbow = device.simplify(&Look::new(Effect::Rainbow, Rgb::hex(0xFF0102)));
        assert_eq!(Wanted::new(&rainbow), RED);
        assert_eq!(Wanted::new(&Look::off()).color, None);
        assert_eq!([0.0, 0.5, 1.0].map(|speed| Wanted::new(&Look { speed, ..Look::off() }).speed), [1, 2, 3]);
    }
}
