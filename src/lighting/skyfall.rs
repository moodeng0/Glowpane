//! Hator Skyfall keyboards (65, 80 and 100). OpenRGB doesn't know them, so Glowpane talks to them directly, with
//! the same messages Hator's own app uses.
//!
//! The effects are built into the keyboard. It remembers what it's told, so it only gets a message when
//! something really changes.
//!
//! Messages are 64 bytes. The first says what to do and the rest is data. One byte is a check: 255 minus
//! everything before it, added up.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, MutexGuard};
use std::thread::sleep;
use std::time::Duration;

use super::device::{Device, Direct, Kind, Mode, Zone};
use super::effects::{Effect, Look, Rgb};
use super::usb::{self, Line};

/// Settings are saved under this, so it stays the same even if the keyboard is too sleepy to say its model.
const NAME: &str = "Hator keyboard";
const MAKER: u16 = 0x379A;
const BY_CABLE: [u16; 2] = [0x1806, 0x1813];
const BY_DONGLE: u16 = 0x1807;
/// The part of the keyboard that takes these messages.
const PURPOSE: (u16, u16) = (0xFFFF, 2);

type Message = [u8; 64];

const SET_KEYS: u8 = 0x07;
const SET_SIDES: u8 = 0x08;
const GET_KEYS: u8 = 0x87;
const GET_SIDES: u8 = 0x88;
const GET_MODEL: u8 = 0x8F;
// These are for the dongle itself.
const CHOOSE: u8 = 0xF6;
const STATUS: u8 = 0xF7;
const FETCH: u8 = 0xFC;
const THE_KEYBOARD: u8 = 10;

/// The numbers a keyboard answers with, its name, and how many keys it has. All of these have side lights.
const MODELS: [(&[u32], &str, i32); 9] = [
    (&[2861, 2862, 3046, 3599, 3600, 3601], "Hator Skyfall 80 Pro", 82),
    (&[2759, 3045, 4478, 4484], "Hator Skyfall 80 Wireless", 82),
    (&[2774, 3174, 3175, 3176], "Hator Skyfall 80", 82),
    (&[2910, 3217, 3602, 3603, 3604], "Hator Skyfall 65 Pro", 67),
    (&[2823, 3050, 3051], "Hator Skyfall 65 Wireless", 67),
    (&[2909, 3048], "Hator Skyfall 65", 67),
    (&[3205, 3320, 4539], "Hator Skyfall 100 Pro", 104),
    (&[3319], "Hator Skyfall 100 Wireless", 104),
    (&[3318], "Hator Skyfall 100", 104),
];

/// Each effect's number for the keys and for the side lights, and the name Glowpane finds it by. In Hator's app
/// Comet is Meteor, or Stream on the sides, and Twinkle is Starlight.
const MODES: [(Effect, &str, u8, u8); 6] = [
    (Effect::Solid, "Static", 1, 1),
    (Effect::Breathing, "Breathing", 2, 2),
    (Effect::ColorCycle, "Color Cycle", 3, 3),
    (Effect::Rainbow, "Rainbow Wave", 4, 4),
    (Effect::Comet, "Comet", 18, 5),
    (Effect::Twinkle, "Twinkle", 6, 2),
];

const OWN_COLOR: u8 = 7;
const ALL_COLORS: u8 = 8;
/// Hator's app sends this instead of pure white.
const WHITE: Rgb = Rgb::hex(0xFAFFFA);

/// Effect, speed, brightness, how to color it, red, green, blue.
type Setting = [u8; 7];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Wanted {
    keys: Setting,
    sides: Setting,
}

impl Wanted {
    fn new(look: &Look) -> Wanted {
        if look.brightness <= 0.0 || *look == Look::off() {
            return Wanted { keys: [1, 0, 0, OWN_COLOR, 0, 0, 0], sides: [1, 0, 0, OWN_COLOR, 0, 0, 0] };
        }
        let (_, _, keys, sides) = MODES.into_iter().find(|mode| mode.0 == look.effect).unwrap_or(MODES[0]);
        let color = if look.color == Rgb::WHITE || !look.effect.uses_color() { WHITE } else { look.color };
        let brightness = 1 + (look.brightness * 3.0).round() as u8;
        let setting = |effect, speed, how| [effect, speed, brightness, how, color.r, color.g, color.b];
        let how = if look.effect == Effect::Rainbow { ALL_COLORS } else { OWN_COLOR };
        let sides_how = if look.effect.uses_color() { OWN_COLOR } else { ALL_COLORS };
        Wanted {
            keys: setting(keys, 4 - (look.speed * 4.0).round() as u8, how), // 0 is the fastest
            sides: setting(sides, (look.speed * 3.0).round() as u8, sides_how),
        }
    }
}

/// What the keys do now, if it's something Glowpane can show.
fn look_of(keys: &Setting) -> Option<Look> {
    let [effect, speed, brightness, how, r, g, b] = *keys;
    if effect == 0 || brightness == 0 {
        return Some(Look::off());
    }
    let effect = MODES.iter().find(|mode| mode.2 == effect)?.0;
    const READY_MADE: [u32; 7] = [0xFF0000, 0xFF8000, 0xFFFF00, 0x00FF00, 0x00FFFF, 0x0000FF, 0xFF00FF];
    let color = match how & 15 {
        ALL_COLORS if effect.uses_color() => return None, // such as breathing in every color
        ready_made @ 0..=6 => Rgb::hex(READY_MADE[ready_made as usize]),
        _ if (Rgb { r, g, b }) == WHITE => Rgb::WHITE,
        _ => Rgb { r, g, b },
    };
    let speed = 4u8.saturating_sub(speed) as f64 / 4.0;
    let brightness = [0.1, 1.0 / 3.0, 2.0 / 3.0, 1.0][brightness.min(4) as usize - 1];
    Some(Look { speed, brightness, ..Look::new(effect, color) })
}

fn message(what: u8, data: &[u8], check_at: usize) -> Message {
    let mut message = [0; 64];
    message[0] = what;
    message[1..=data.len()].copy_from_slice(data);
    message[check_at] = 255 - message[..check_at].iter().fold(0, |sum: u8, byte| sum.wrapping_add(*byte));
    message
}

// ---- Sending ----

trait Talk {
    fn send(&self, message: &Message) -> bool;
    fn fetch(&self) -> Option<Message>;
}

impl Talk for Line {
    fn send(&self, message: &Message) -> bool {
        self.send_feature(message).is_ok()
    }

    fn fetch(&self) -> Option<Message> {
        self.fetch_feature().ok()
    }
}

/// An open line to the keyboard. The dongle passes messages on, but only one at a time and when it's ready.
struct Keyboard<L> {
    line: L,
    by_dongle: bool,
    is_chosen: bool,
    /// Two conversations at once would get each other's answers.
    _turn: Option<MutexGuard<'static, ()>>,
}

const MOMENT: Duration = Duration::from_millis(10);

impl Keyboard<Line> {
    fn open(address: &str) -> Option<Keyboard<Line>> {
        static TURN: Mutex<()> = Mutex::new(());
        let turn = TURN.lock().unwrap_or_else(|broken| broken.into_inner());
        let by_dongle = address.contains(&format!("pid_{BY_DONGLE:04x}"));
        Some(Keyboard { line: Line::open(address).ok()?, by_dongle, is_chosen: false, _turn: Some(turn) })
    }
}

impl<L: Talk> Keyboard<L> {
    // Waits until the dongle is ready to pass something on (byte 5) or has an answer (byte 0).
    fn wait_for_dongle(&self, byte: usize) -> bool {
        let mut times_asleep = 0;
        for _ in 0..5 {
            sleep(MOMENT * 10);
            let mut ask = [0; 64];
            ask[0] = STATUS;
            if !self.line.send(&ask) {
                return false;
            }
            sleep(MOMENT);
            let Some(status) = self.line.fetch() else { return false };
            if status[3] != 0 {
                // It's asleep or switched off. Once could be an answer meant for another app.
                times_asleep += 1;
                if times_asleep == 2 {
                    return false;
                }
                continue;
            }
            // 1 is a keyboard, 2 a mouse and 3 is both.
            if matches!(status[6], 1 | 3) && status[byte] == 1 {
                return true;
            }
        }
        false
    }

    fn tell(&mut self, message: &Message) -> bool {
        if self.by_dongle {
            if !self.wait_for_dongle(5) {
                return false;
            }
            sleep(MOMENT);
            if !self.is_chosen {
                let mut choose = [0; 64];
                (choose[0], choose[1]) = (CHOOSE, THE_KEYBOARD);
                self.is_chosen = self.line.send(&choose);
            }
        }
        sleep(MOMENT);
        self.line.send(message)
    }

    fn ask(&mut self, what: u8) -> Option<Message> {
        if !self.tell(&message(what, &[], 7)) {
            return None;
        }
        if self.by_dongle {
            if !self.wait_for_dongle(0) {
                return None;
            }
            sleep(MOMENT);
            let mut fetch = [0; 64];
            fetch[0] = FETCH;
            self.line.send(&fetch);
        }
        sleep(MOMENT);
        self.line.fetch().filter(|answer| answer[0] == what)
    }

    fn setting(&mut self, what: u8) -> Option<Setting> {
        (0..2).find_map(|_| self.ask(what)).and_then(|answer| answer[1..8].try_into().ok())
    }

    fn model(&mut self) -> Option<u32> {
        self.ask(GET_MODEL).map(|answer| u32::from_le_bytes([answer[1], answer[2], answer[3], answer[4]]))
    }

    /// True once there's nothing left to do. The keyboard only gets what it doesn't show already.
    fn show(&mut self, wanted: &Wanted, known: &mut Known) -> bool {
        known.model = known.model.or_else(|| (0..3).find_map(|_| self.model()));
        let has_sides = known.model.is_some_and(|model| about(model).is_some());
        // The first round sends. The others check that it arrived, and send it again if it got lost on the way.
        for round in 0..=MOST_TRIES {
            let keys = (SET_KEYS, GET_KEYS, wanted.keys, &mut known.keys);
            let sides = (SET_SIDES, GET_SIDES, wanted.sides, &mut known.sides);
            let mut is_done = true;
            for (set, get, wanted, part) in [Some(keys), has_sides.then_some(sides)].into_iter().flatten() {
                if part.now.is_none() {
                    part.hear(self.setting(get));
                }
                if part.now == Some(wanted) || part.tries_for(wanted) == MOST_TRIES {
                    *part = Part { now: Some(wanted), sent: None };
                    continue;
                }
                if part.now.is_none() && round > 0 {
                    return false; // it doesn't answer right now
                }
                if !self.tell(&message(set, &wanted, 8)) {
                    return false;
                }
                part.sent = Some(Sent { what: wanted, before: part.now, tries: part.tries_for(wanted) + 1 });
                part.now = None;
                is_done = false;
                sleep(MOMENT * 10); // it needs a moment to save
            }
            if is_done {
                return true;
            }
        }
        true
    }
}

fn about(model: u32) -> Option<(&'static str, i32)> {
    MODELS.iter().find(|(numbers, ..)| numbers.contains(&model)).map(|(_, name, keys)| (*name, *keys))
}

/// What the keyboard told us so far.
#[derive(Default)]
struct Known {
    model: Option<u32>,
    keys: Part,
    sides: Part,
}

/// Every message is saved in the keyboard's memory, so it doesn't get the same one over and over.
const MOST_TRIES: u32 = 3;

/// The keys or the side lights.
#[derive(Default)]
struct Part {
    now: Option<Setting>,
    /// The last message, until we know that it arrived.
    sent: Option<Sent>,
}

struct Sent {
    what: Setting,
    before: Option<Setting>,
    tries: u32,
}

impl Part {
    fn tries_for(&self, wanted: Setting) -> u32 {
        self.sent.as_ref().filter(|sent| sent.what == wanted).map_or(0, |sent| sent.tries)
    }

    /// Takes in what the keyboard says it shows.
    fn hear(&mut self, now: Option<Setting>) {
        self.now = now;
        // Any change means the message arrived, even if the keyboard writes it a little differently.
        if let (Some(now), Some(sent)) = (now, &self.sent)
            && sent.before.is_some_and(|before| before != now)
        {
            *self = Part { now: Some(sent.what), sent: None };
        }
    }
}

/// The address of the keyboard, if one is plugged in. The cable wins if both are.
pub fn find(known: &[&str]) -> Option<String> {
    usb::choose(&[BY_CABLE[0], BY_CABLE[1], BY_DONGLE].map(|product| (MAKER, product)), PURPOSE, known)
}

/// A keyboard that's plugged in, with a helper that sends its messages. The helper waits for slow answers, so
/// the other lights don't have to.
struct Skyfall {
    address: String,
    wanted: Sender<Wanted>,
}

impl Direct for Skyfall {
    fn address(&self) -> &str {
        &self.address
    }

    fn show(&self, _: &Device, look: &Look) {
        let _ = self.wanted.send(Wanted::new(look));
    }
}

/// Describes the keyboard the way OpenRGB describes its devices.
pub fn describe(address: String) -> Device {
    let mut known = Known::default();
    if let Some(mut keyboard) = Keyboard::open(&address) {
        known.model = keyboard.model();
        if known.model.is_some() {
            known.keys.now = keyboard.setting(GET_KEYS);
        }
    }
    let model = known.model;
    let look = known.keys.now.as_ref().and_then(look_of);
    let (wanted, inbox) = channel();
    let to = address.clone();
    let _ = std::thread::Builder::new().name("hator".into()).stack_size(256 * 1024).spawn(move || help(&to, &inbox, known));

    let (name, keys) = model.and_then(about).unwrap_or((NAME, 82));
    let modes = MODES.iter().zip(0..).map(|((effect, name, value, _), index)| Mode {
        index,
        name: name.to_string(),
        value: *value as i32,
        flags: Mode::SAVES_AUTOMATICALLY | if effect.uses_color() { Mode::HAS_OWN_COLOR } else { 0 },
        ..Default::default()
    });
    let device = Device {
        index: u32::MAX, // OpenRGB doesn't have it
        name: name.into(),
        key: NAME.into(),
        kind: Kind::Keyboard,
        modes: modes.collect(),
        zones: vec![Zone { index: 0, name: "Keyboard".into(), light_count: keys, min: keys, max: keys }],
        positions: vec![(0.5, 0.5); keys as usize],
        active_mode: -1,
        first_color: Rgb::BLACK,
        state: Default::default(),
        direct: Some(Box::new(Skyfall { address, wanted })),
    };
    if let Some(look) = look {
        device.assume_look(look);
    }
    device
}

fn help(address: &str, inbox: &Receiver<Wanted>, mut known: Known) {
    while let Ok(mut wanted) = inbox.recv() {
        loop {
            while let Ok(newer) = inbox.try_recv() {
                wanted = newer;
            }
            if Keyboard::open(address).is_some_and(|mut keyboard| keyboard.show(&wanted, &mut known)) {
                break;
            }
            // Wireless keyboards fall asleep, so keep looking. That only asks the dongle.
            match inbox.recv_timeout(Duration::from_secs(5)) {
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

    /// A pretend keyboard that behaves the way Hator's app expects, by cable or behind a dongle.
    struct Pretend {
        by_dongle: bool,
        asleep: bool,
        keys: Setting,
        sides: Setting,
        is_chosen: bool,
        waiting: Option<Message>,
        next: Message,
        saves: u32,
        /// How many messages get lost on the way, and how many answers another app takes first.
        lost: u32,
        taken: u32,
        /// Never says what it shows.
        is_shy: bool,
    }

    impl Talk for RefCell<Pretend> {
        fn send(&self, message: &Message) -> bool {
            let mut it = self.borrow_mut();
            if it.by_dongle {
                match message[0] {
                    STATUS => {
                        it.next = [0; 64];
                        it.next[0] = it.waiting.is_some() as u8;
                        it.next[3] = it.asleep as u8;
                        (it.next[5], it.next[6]) = (1, 1);
                        return true;
                    }
                    CHOOSE => {
                        assert_eq!(message[1], 10);
                        it.is_chosen = true;
                        return true;
                    }
                    FETCH => {
                        it.next = it.waiting.take().expect("nothing to fetch");
                        return true;
                    }
                    _ => assert!(it.is_chosen && !it.asleep, "the dongle wasn't ready"),
                }
            }
            let check_at = if matches!(message[0], SET_KEYS | SET_SIDES) { 8 } else { 7 };
            let sum: u32 = message[..check_at].iter().map(|byte| *byte as u32).sum();
            assert_eq!(message[check_at] as u32, 255 - (sum & 255), "the check byte is wrong");
            if matches!(message[0], SET_KEYS | SET_SIDES) && it.lost > 0 {
                it.lost -= 1;
                return true;
            }
            let mut answer = [0; 64];
            answer[0] = message[0];
            match message[0] {
                SET_KEYS => (it.keys, it.saves) = (message[1..8].try_into().unwrap(), it.saves + 1),
                SET_SIDES => (it.sides, it.saves) = (message[1..8].try_into().unwrap(), it.saves + 1),
                GET_KEYS => answer[1..8].copy_from_slice(&it.keys),
                GET_SIDES => answer[1..8].copy_from_slice(&it.sides),
                GET_MODEL => answer[1..5].copy_from_slice(&3599u32.to_le_bytes()),
                other => panic!("Hator's app never sends {other:#x}"),
            }
            if (it.is_shy && matches!(message[0], GET_KEYS | GET_SIDES)) || (message[0] >= 0x80 && it.taken > 0) {
                it.taken = it.taken.saturating_sub(1);
                answer = [0x55; 64];
            }
            if it.by_dongle {
                it.waiting = Some(answer).filter(|_| message[0] >= 0x80);
            } else {
                it.next = answer;
            }
            true
        }

        fn fetch(&self) -> Option<Message> {
            Some(self.borrow().next)
        }
    }

    fn keyboard(by_dongle: bool) -> Keyboard<RefCell<Pretend>> {
        let rainbow = [4, 2, 4, 8, 0, 0, 0];
        let line = Pretend { by_dongle, asleep: false, keys: rainbow, sides: rainbow, is_chosen: false, waiting: None, next: [0; 64], saves: 0, lost: 0, taken: 0, is_shy: false };
        Keyboard { line: RefCell::new(line), by_dongle, is_chosen: false, _turn: None }
    }

    #[test]
    fn a_color_reaches_the_keys_and_the_sides_once() {
        for by_dongle in [false, true] {
            let (mut keyboard, mut known) = (keyboard(by_dongle), Known::default());
            let red = Wanted::new(&Look::new(Effect::Solid, Rgb::hex(0xFF0000)));
            assert!(keyboard.show(&red, &mut known) && keyboard.show(&red, &mut known));
            let it = keyboard.line.borrow();
            assert_eq!((it.keys, it.sides, it.saves), ([1, 2, 4, 7, 255, 0, 0], [1, 2, 4, 7, 255, 0, 0], 2));
            assert_eq!(known.model.and_then(about), Some(("Hator Skyfall 80 Pro", 82)));
        }
    }

    #[test]
    fn nothing_is_saved_when_it_already_looks_right() {
        let (mut keyboard, mut known) = (keyboard(true), Known::default());
        let look = Look { speed: 0.25, ..Look::new(Effect::Rainbow, Rgb::hex(0x123456)) };
        let wanted = Wanted::new(&look);
        (keyboard.line.get_mut().keys, keyboard.line.get_mut().sides) = (wanted.keys, wanted.sides);
        assert!(keyboard.show(&wanted, &mut known));
        assert_eq!(keyboard.line.borrow().saves, 0);
    }

    #[test]
    fn a_sleeping_keyboard_gets_it_after_waking_up() {
        let (mut keyboard, mut known) = (keyboard(true), Known::default());
        keyboard.line.get_mut().asleep = true;
        let off = Wanted::new(&Look::off());
        assert!(!keyboard.show(&off, &mut known));
        assert_eq!(keyboard.line.borrow().saves, 0);
        keyboard.line.get_mut().asleep = false;
        assert!(keyboard.show(&off, &mut known));
        assert_eq!(keyboard.line.borrow().keys[2], 0);
    }

    #[test]
    fn a_lost_message_is_sent_again() {
        let (mut keyboard, mut known) = (keyboard(true), Known::default());
        keyboard.line.get_mut().lost = 2;
        let red = Wanted::new(&Look::new(Effect::Solid, Rgb::hex(0xFF0000)));
        assert!(keyboard.show(&red, &mut known));
        let it = keyboard.line.borrow();
        assert_eq!((it.keys, it.sides, it.saves), (red.keys, red.sides, 2));
    }

    #[test]
    fn another_app_taking_answers_does_no_harm() {
        let (mut keyboard, mut known) = (keyboard(true), Known::default());
        keyboard.line.get_mut().taken = 1;
        let red = Wanted::new(&Look::new(Effect::Solid, Rgb::hex(0xFF0000)));
        assert!(keyboard.show(&red, &mut known));
        keyboard.line.get_mut().taken = 1;
        let blue = Wanted::new(&Look::new(Effect::Solid, Rgb::hex(0x0000FF)));
        assert!(keyboard.show(&blue, &mut known));
        let it = keyboard.line.borrow();
        assert_eq!((it.keys, it.sides, it.saves), (blue.keys, blue.sides, 4));
    }

    #[test]
    fn a_keyboard_that_never_says_what_it_shows_isnt_told_forever() {
        let (mut keyboard, mut known) = (keyboard(true), Known::default());
        keyboard.line.get_mut().is_shy = true;
        let red = Wanted::new(&Look::new(Effect::Solid, Rgb::hex(0xFF0000)));
        let rounds = (0..20).take_while(|_| !keyboard.show(&red, &mut known)).count();
        assert!(rounds < 20);
        assert!(keyboard.show(&red, &mut known));
        let it = keyboard.line.borrow();
        assert_eq!((it.keys, it.sides, it.saves), (red.keys, red.sides, 2 * MOST_TRIES));
    }

    #[test]
    fn messages_match_what_hators_own_app_sends() {
        // Green breathing, middle speed, full brightness
        let wanted = Wanted::new(&Look::new(Effect::Breathing, Rgb::hex(0x00FF00)));
        assert_eq!(message(SET_KEYS, &wanted.keys, 8)[..10], [7, 2, 2, 4, 7, 0, 255, 0, 255 - (7 + 2 + 2 + 4 + 7 + 255 - 256) as u8, 0]);
        assert_eq!(message(GET_MODEL, &[], 7)[..9], [0x8F, 0, 0, 0, 0, 0, 0, 0x70, 0]);
    }

    #[test]
    fn it_can_show_colors_but_never_streams_them() {
        let device = describe("nothing".into());
        assert!(!device.has_live_colors());
        for effect in [Effect::Solid, Effect::Breathing, Effect::ColorCycle, Effect::Rainbow, Effect::Comet, Effect::Twinkle] {
            assert!(device.can_show(effect), "{effect:?}");
        }
        let fire = device.simplify(&Look::new(Effect::Fire, Rgb::hex(0xFF8800)));
        assert_eq!((fire.effect, fire.color), (Effect::Solid, Rgb::hex(0xFF8800)));
    }

    #[test]
    fn reading_a_look_back_gives_the_same_look() {
        for (effect, ..) in MODES {
            for color in [Rgb::WHITE, Rgb::hex(0x0090FF)] {
                let look = Look { speed: 0.75, brightness: 1.0, ..Look::new(effect, color) };
                let back = look_of(&Wanted::new(&look).keys).unwrap();
                assert_eq!((back.effect, back.speed, back.brightness), (effect, 0.75, 1.0));
                assert!(!effect.uses_color() || back.color == color);
            }
        }
        assert_eq!(look_of(&Wanted::new(&Look::off()).keys), Some(Look::off()));
        assert_eq!(look_of(&[9, 0, 4, 8, 0, 0, 0]), None); // one of Hator's that Glowpane doesn't have
    }
}
