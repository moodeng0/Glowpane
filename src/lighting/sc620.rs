//! The AULA SC620 mouse. OpenRGB doesn't know it, so Glowpane talks to it directly.
//!
//! It plays its own effects and has no way to pick a color. It remembers what it's told, so it only gets a
//! message when something really changes.
//!
//! Messages are 64 bytes, after a 0 that Windows wants in front:
//!   1: 0x55 (answers have 0xAA)   2: what to do   3: 0xA5   4: all the bytes after this one, added up
//!   5: how much data   6, 7: where it goes   8: which profile, from 0   9 and up: the data

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use super::device::{Device, Direct, Kind, Mode, Zone};
use super::effects::{Effect, Look, Rgb};
use super::usb::{self, Line};

const NAME: &str = "AULA SC620";
const BY_CABLE: (u16, u16) = (0xA8A4, 0x2255);
const BY_DONGLE: (u16, u16) = (0xA8A5, 0x2255);
/// The part of the mouse that takes these messages.
const PURPOSE: (u16, u16) = (0xFF01, 0x10);

const READ_SETTINGS: u8 = 0x0E;
const SET_LIGHT: u8 = 0x21;

const SIZE: usize = 65;
type Message = [u8; SIZE];

/// The names are ones Glowpane already knows. In AULA's own app they're Wave, Neon, YOYO Ball, Breathing Loop
/// and Off.
const MODES: [(&str, i32); 5] = [("Rainbow Wave", 0), ("Color Cycle", 1), ("Comet", 3), ("Breathing", 5), ("Off", OFF)];
const OFF: i32 = 6;

fn message(what: u8, length: u8, data: &[u8]) -> Message {
    let mut message = [0; SIZE];
    (message[1], message[2], message[3], message[5]) = (0x55, what, 0xA5, length);
    message[9..9 + data.len()].copy_from_slice(data);
    message[4] = message[5..].iter().fold(0, |sum: u8, byte| sum.wrapping_add(*byte));
    message
}

fn set_light(mode: i32) -> Message {
    message(SET_LIGHT, 3, &[0, 0, mode as u8])
}

// Sends a message and waits for the mouse to say it understood. A sleeping mouse doesn't answer.
fn ask(line: &Line, message: &Message, wait: Duration) -> Option<Message> {
    line.write(message, wait).ok()?;
    // Something else may arrive first, such as news about the battery or an answer for AULA's own app.
    let started = Instant::now();
    while started.elapsed() < wait {
        let answer = line.read(wait.saturating_sub(started.elapsed())).ok()?;
        if answer[1] == 0xAA && answer[2] == message[2] {
            return Some(answer);
        }
    }
    None
}

/// The address of the mouse, if one is plugged in. The cable wins if both are.
pub fn find(known: &[&str]) -> Option<String> {
    usb::choose(&[BY_CABLE, BY_DONGLE], PURPOSE, known).into_iter().next()
}

/// A mouse that's plugged in, with a helper that sends its messages. The helper waits for slow answers, so the
/// other lights don't have to.
struct Sc620 {
    address: String,
    wanted: Sender<i32>,
}

impl Direct for Sc620 {
    fn address(&self) -> &str {
        &self.address
    }

    fn show(&self, device: &Device, look: &Look) {
        let is_off = look.brightness <= 0.0 || *look == Look::off();
        let mode = if is_off { Some(OFF) } else { device.built_in(look.effect).map(|mode| mode.value) };
        if let Some(mode) = mode {
            let _ = self.wanted.send(mode);
        }
    }
}

/// Describes the mouse the way OpenRGB describes its devices.
pub fn describe(address: String) -> Device {
    const SOON: Duration = Duration::from_millis(250);
    let current = Line::open(&address)
        .ok()
        .and_then(|line| ask(&line, &message(READ_SETTINGS, 0x2E, &[]), SOON))
        .and_then(|answer| MODES.iter().position(|(_, value)| *value == answer[10] as i32));
    let (wanted, inbox) = channel();
    let to = address.clone();
    let now = current.map(|place| MODES[place].1);
    let _ = std::thread::Builder::new().name("aula".into()).stack_size(256 * 1024).spawn(move || help(&to, &inbox, now));

    let modes = MODES.iter().zip(0..).map(|((name, value), index)| Mode {
        index,
        name: name.to_string(),
        value: *value,
        flags: Mode::SAVES_AUTOMATICALLY,
        ..Default::default()
    });
    let device = Device {
        index: u32::MAX, // OpenRGB doesn't have it
        name: NAME.into(),
        key: NAME.into(),
        location: String::new(),
        kind: Kind::Mouse,
        modes: modes.collect(),
        zones: vec![Zone { index: 0, name: "Mouse".into(), light_count: 1, min: 1, max: 1 }],
        positions: vec![(0.5, 0.5)],
        active_mode: current.map_or(-1, |place| place as i32),
        first_color: Rgb::BLACK,
        state: Default::default(),
        direct: Some(Box::new(Sc620 { address, wanted })),
    };
    if let Some(place) = current {
        device.assume_look(look_of(&device.modes[place]));
    }
    device
}

// `now` is the mode it has already, if we know.
fn help(address: &str, inbox: &Receiver<i32>, mut now: Option<i32>) {
    const TRIES: u32 = 60;
    while let Ok(mut mode) = inbox.recv() {
        // Wireless mice fall asleep, so keep trying for a while.
        for _ in 0..TRIES {
            while let Ok(newer) = inbox.try_recv() {
                mode = newer;
            }
            if now == Some(mode) {
                break;
            }
            const LONG: Duration = Duration::from_secs(1);
            if let Ok(line) = Line::open(address)
                && ask(&line, &set_light(mode), LONG).is_some()
            {
                ask(&line, &message(READ_SETTINGS, 0x2E, &[]), LONG); // only for the notes
                now = Some(mode);
                break;
            }
            match inbox.recv_timeout(Duration::from_secs(5)) {
                Ok(newer) => mode = newer,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return, // unplugged
            }
        }
    }
}

/// The look a light mode gives, for showing what the mouse does now.
fn look_of(mode: &Mode) -> Look {
    if mode.value == OFF {
        return Look::off();
    }
    let effect = Effect::ALL.into_iter().find(|effect| effect.built_in_names().contains(&mode.name.as_str()));
    Look::new(effect.unwrap_or(Effect::Rainbow), Rgb::hex(0xFFFFFF))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_match_what_aulas_own_app_sends() {
        let breathing = set_light(5);
        assert_eq!(breathing[..12], [0, 0x55, 0x21, 0xA5, 3 + 5, 3, 0, 0, 0, 0, 0, 5]);
        assert!(breathing[12..].iter().all(|byte| *byte == 0));
        assert_eq!(message(READ_SETTINGS, 0x2E, &[])[..9], [0, 0x55, 0x0E, 0xA5, 0x2E, 0x2E, 0, 0, 0]);
    }

    #[test]
    fn it_never_pretends_to_have_colors() {
        let device = describe("nothing".into());
        assert!(!device.has_live_colors() && !device.can_show(Effect::Solid) && !device.can_show(Effect::Fire));
        for effect in [Effect::Rainbow, Effect::ColorCycle, Effect::Breathing, Effect::Comet] {
            assert!(device.can_show(effect));
            assert_eq!(look_of(device.built_in(effect).unwrap()).effect, effect);
        }
    }

    #[test]
    fn it_keeps_showing_the_old_effect_when_it_cant_do_the_new_one() {
        let device = describe("nothing".into());
        device.set_look(Look::new(Effect::Rainbow, Rgb::hex(0xFF0000)), true, true, None);
        let rainbow = device.shown().at(0.2, 0.5);
        device.set_look(Look::new(Effect::Solid, Rgb::hex(0x00FF00)), true, true, None);
        assert_eq!(device.shown().at(0.2, 0.5), rainbow);
    }
}
