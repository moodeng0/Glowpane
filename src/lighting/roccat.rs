//! Roccat mice. Glowpane talks to them directly, so they work without OpenRGB, which only knows some of them.
//!
//! The messages come from free programs that work with these mice: Eruption (eruption-project.org), OpenRGB and
//! roccat-tools (roccat.sourceforge.net). The ones for the Kone XP Air were shared in OpenRGB's issue 5411.
//! They only change what the lights show now. Nothing is saved in the mouse, and unplugging it undoes everything.
//! Two mice can't do that. They're in `roccat_saved`.

use std::time::Duration;

use super::device::{Describe, Device, Kind};
use super::effects::Rgb;
use super::roccat_saved;
use super::stream::{Lights, Stream, describe};
use super::usb::{self, Line};

pub const ROCCAT: u16 = 0x1E7D;
/// Bought Roccat, so newer ones have this number.
const TURTLE_BEACH: u16 = 0x10F5;

/// Which message sets the colors.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// Kain 100, Kone Pure Ultra, Burst, Kone Pro and others from the same years.
    Usual,
    KoneAimo,
    KoneXp,
    KovaAimo,
    KainWireless,
    KoneProAir,
    BurstProAir,
    KoneXpAir { by_cable: bool },
    /// "TalkFX" with a color for every light: Kone XTD, Tyon and Nyth.
    Talk,
    /// "TalkFX" with one color for the whole mouse: Kone[+], Kone Pure and Kone XTD Optical.
    TalkOnce,
    /// Only takes colors that it saves.
    Saved,
}

/// The mice we know by number. OpenRGB's names are used where it has one, so a look stays with the mouse if
/// OpenRGB comes or goes.
const KNOWN: [(u16, u16, &str, Way); 34] = [
    (ROCCAT, 0x2D00, "Kain 100 AIMO", Way::Usual),
    (ROCCAT, 0x2DD2, "Kone Pure Ultra", Way::Usual),
    (ROCCAT, 0x2DE1, "Burst Pro", Way::Usual),
    (ROCCAT, 0x2DE6, "Burst Core", Way::Usual),
    (ROCCAT, 0x2C88, "Kone Pro", Way::Usual),
    (ROCCAT, 0x2E27, "Kone Aimo", Way::KoneAimo),
    (ROCCAT, 0x2E2C, "Kone Aimo 16K", Way::KoneAimo),
    (ROCCAT, 0x2C8B, "Kone XP", Way::KoneXp),
    (ROCCAT, 0x2CF1, "Kova AIMO", Way::KovaAimo),
    (ROCCAT, 0x2CF3, "Kova AIMO", Way::KovaAimo),
    (ROCCAT, 0x2D5F, "Kain 200 AIMO", Way::KainWireless),
    (ROCCAT, 0x2D60, "Kain 200 AIMO", Way::KainWireless),
    (ROCCAT, 0x2C8E, "Kone Pro Air", Way::KoneProAir),
    (ROCCAT, 0x2C92, "Kone Pro Air (Wired)", Way::KoneProAir),
    (ROCCAT, 0x2CA6, "Burst Pro Air", Way::BurstProAir),
    (TURTLE_BEACH, 0x5017, "Kone XP Air", Way::KoneXpAir { by_cable: false }),
    (TURTLE_BEACH, 0x5015, "Kone XP Air", Way::KoneXpAir { by_cable: true }),
    (ROCCAT, 0x2E22, "Kone XTD", Way::Talk),
    (ROCCAT, 0x2E4A, "Tyon", Way::Talk),
    (ROCCAT, 0x2E4B, "Tyon", Way::Talk),
    (ROCCAT, 0x2E7C, "Nyth", Way::Talk),
    (ROCCAT, 0x2E7D, "Nyth", Way::Talk),
    (ROCCAT, 0x2E23, "Kone XTD Optical", Way::TalkOnce),
    (ROCCAT, 0x2D51, "Kone[+]", Way::TalkOnce),
    (ROCCAT, 0x2DBE, "Kone Pure", Way::TalkOnce),
    (ROCCAT, 0x2DBF, "Kone Pure Military", Way::TalkOnce),
    (ROCCAT, 0x2DB4, "Kone Pure Optical", Way::TalkOnce),
    (ROCCAT, 0x2DC2, "Kone Pure Optical", Way::TalkOnce),
    (ROCCAT, 0x2DCB, "Kone Pure SE", Way::TalkOnce),
    (ROCCAT, 0x2E24, "Kone EMP", Way::Saved),
    (ROCCAT, 0x2CEE, "Kova", Way::Saved),
    (ROCCAT, 0x2CEF, "Kova", Way::Saved),
    (ROCCAT, 0x2CF0, "Kova", Way::Saved),
    // The original Kone, the Kova[+], Savu, Pyra and Lua only have a few fixed colors, or none.
    (ROCCAT, 0x2CED, "", Way::Saved),
];

/// Works out how to talk to one part of a mouse, from its numbers, its purpose and the messages it takes. New
/// models often take the same ones as older mice, so this can find ones that aren't on the list.
fn way(maker: u16, product: u16, purpose: (u16, u16), features: &[(u8, usize)]) -> Option<Way> {
    let takes = |report: u8| features.iter().find(|(own, _)| *own == report).map(|(_, length)| *length);
    if let Some((.., name, way)) = KNOWN.iter().find(|(its, number, ..)| (*its, *number) == (maker, product)) {
        let fits = match way {
            _ if name.is_empty() => false,
            Way::Usual | Way::KoneAimo | Way::KoneXp => takes(0x0D).is_some(),
            Way::KovaAimo => takes(0x0A).is_some(),
            Way::KainWireless => takes(0x08).is_some_and(|length| length >= 11),
            Way::KoneProAir => purpose == (if product == 0x2C92 { 0xFF13 } else { 0xFF00 }, 1),
            Way::BurstProAir | Way::KoneXpAir { .. } => takes(0x06).is_some_and(|length| length >= 30),
            Way::Talk | Way::TalkOnce => takes(0x10).is_some(),
            Way::Saved => takes(0x06).is_some() && takes(0x04).is_some(),
        };
        return fits.then_some(*way);
    }
    // Only mice have these numbers. Keyboards start at 2F00.
    if maker != ROCCAT || !(0x2C00..0x2F00).contains(&product) {
        return None;
    }
    match (takes(0x0D), takes(0x0E)) {
        (Some(11), Some(6)) => Some(Way::Usual),
        (Some(46), Some(6)) => Some(Way::KoneAimo),
        (Some(122), Some(6)) => Some(Way::KoneXp),
        _ => (takes(0x10) == Some(16)).then_some(Way::TalkOnce),
    }
}

fn name(maker: u16, product: u16, own: Option<String>) -> String {
    if let Some((_, _, known, _)) = KNOWN.iter().find(|(its, number, ..)| (*its, *number) == (maker, product)) {
        return format!("Roccat {known}");
    }
    let own = own.unwrap_or("mouse".into());
    let short = if own.to_lowercase().starts_with("roccat ") { own[7..].trim() } else { &own };
    format!("Roccat {short}")
}

/// Where the lights are, in the order the mouse wants them. The front of the mouse is at the top.
fn positions(way: Way, product: u16) -> Vec<(f64, f64)> {
    const WHEEL: (f64, f64) = (0.5, 0.2);
    const LOGO: (f64, f64) = (0.5, 0.8);
    let side = |x: f64, count: usize| (0..count).map(move |i| (x, 0.2 + 0.6 * i as f64 / (count - 1) as f64));
    match way {
        Way::Usual if product == 0x2DD2 => vec![LOGO],
        Way::Usual if product == 0x2DE6 => vec![WHEEL],
        Way::Usual if product == 0x2C88 => vec![(0.25, 0.2), (0.75, 0.2)], // under the two buttons
        Way::KoneProAir => vec![(0.25, 0.2), (0.75, 0.2)],
        Way::KoneAimo => [WHEEL].into_iter().chain(side(0.1, 4)).chain(side(0.9, 4)).chain([(0.3, 0.95), (0.7, 0.95)]).collect(),
        Way::KoneXp => side(0.1, 9).chain(side(0.9, 9)).chain([WHEEL, (0.5, 0.35)]).collect(),
        Way::BurstProAir => vec![WHEEL, LOGO, (0.25, 0.2), (0.75, 0.2)],
        Way::KoneXpAir { .. } => vec![WHEEL, (0.1, 0.4), (0.9, 0.4), (0.2, 0.9), (0.8, 0.9)],
        Way::Talk if product == 0x2E22 => vec![(0.1, 0.2), (0.1, 0.8), (0.9, 0.2), (0.9, 0.8)],
        Way::TalkOnce | Way::Saved => vec![(0.5, 0.5)],
        Way::Usual | Way::KovaAimo | Way::KainWireless | Way::Talk => vec![WHEEL, LOGO],
    }
}

/// The message that shows these colors. For the Kone Pro Air it starts with a 0 that Windows wants.
fn message(way: Way, colors: &[Rgb]) -> Vec<u8> {
    let color = |place: usize| colors.get(place).or(colors.first()).map_or([0; 3], |c| [c.r, c.g, c.b]);
    let both = [color(0), color(1)].concat();
    match way {
        Way::Usual => [&[0x0D, 0x0B], &both[..], &[0; 3]].concat(),
        Way::KoneAimo => [0x0D, 0x2E].into_iter().chain((0..11).flat_map(|i| color(i).into_iter().chain([0]))).collect(),
        Way::KoneXp => [0x0D, 0x7A].into_iter().chain((0..20).flat_map(|i| color(i).into_iter().chain([0xFF; 3]))).collect(),
        Way::KovaAimo => [&[0x0A, 0x08], &both[..]].concat(),
        Way::KainWireless => {
            let mut message = [&[0x08, 0x09, 0x33, 0x00], &both[..]].concat();
            message.push(message.iter().fold(0, |check, byte| check ^ byte));
            message.resize(22, 0);
            message
        }
        Way::KoneProAir => [&[0, 0x10, 0x10, 0x0B, 0, 0x09, 100, 100, 100, 0x0B], &both[..]].concat(),
        Way::BurstProAir => {
            let lights = (0..4).flat_map(|i| [i as u8 + 1, 0xFF].into_iter().chain(color(i)));
            let mut message: Vec<u8> = [0x06, 0x01, 0x4C, 0x06, 0x14].into_iter().chain(lights).collect();
            message.resize(30, 0);
            message
        }
        Way::KoneXpAir { by_cable } => {
            let start = [0x06, !by_cable as u8, 0x4D, 0x06, 0x15, 0, 0, 0];
            let mut message: Vec<u8> = start.into_iter().chain((0..5).flat_map(color)).collect();
            message.resize(30, 0);
            message
        }
        Way::Talk => {
            let mut message = [&[0x10, 0x10, 0x02, 0x01], &both[..]].concat();
            if colors.len() > 2 {
                message.extend([color(2), color(3)].concat());
            }
            message.resize(16, 0);
            message
        }
        // The three FFs leave its other TalkFX features alone.
        Way::TalkOnce => [&[0x10, 0x10, 0xFF, 0xFF, 0xFF, 0x01, 0x01, 0x00, 0x01, 0x01], &color(0)[..], &color(0)[..]].concat(),
        Way::Saved => vec![],
    }
}

/// What it wants to hear before the first colors.
fn greeting(way: Way) -> Vec<Vec<u8>> {
    match way {
        // Show our colors instead of its own effect.
        Way::Usual | Way::KoneAimo | Way::KoneXp | Way::KovaAimo => vec![vec![0x0E, 0x06, 0x01, 0x01, 0x00, 0xFF]],
        Way::KoneXpAir { by_cable } => {
            let to = !by_cable as u8; // 0 is whatever's plugged in, 1 is the mouse on the other side of the dongle
            let greeting: [&[u8]; 10] = [
                &[to, 0x13, 0x07, 0x02],
                &[0, 0x00, 0x04],
                &[0, 0x00, 0x05],
                &[to, 0x35, 0x07],
                &[to, 0x00, 0x04],
                &[to, 0x00, 0x05],
                &[to, 0x4E, 0x06, 0x04, 0x01, 0x01, 0x01, 0xFF],
                &[to, 0x44, 0x07],
                &[to, 0x49, 0x06, 0x01, 0x04],
                &[to, 0x44, 0x07],
            ];
            greeting.iter().map(|rest| [&[0x06], *rest].concat()).collect()
        }
        _ => vec![],
    }
}

struct Mouse {
    address: String,
    way: Way,
    /// `None` until there's something to send, and after a problem.
    line: Option<Line>,
}

impl Lights for Mouse {
    const GAP: Duration = Duration::from_millis(33);

    fn paint(&mut self, colors: &[Rgb]) -> bool {
        if self.line.is_none() {
            let open = if self.way == Way::KoneProAir { Line::open } else { Line::open_for_features };
            self.line = open(&self.address).ok();
            if let Some(line) = &self.line {
                for part in greeting(self.way) {
                    let _ = line.send_numbered(&part);
                    std::thread::sleep(Duration::from_millis(40));
                }
            }
        }
        let message = message(self.way, colors);
        let worked = self.line.as_ref().is_some_and(|line| {
            if self.way == Way::KoneProAir {
                let mut whole = [0; 65];
                whole[..message.len()].copy_from_slice(&message);
                line.write_quietly(&whole, Duration::from_millis(500)).is_ok()
            } else {
                line.send_numbered(&message).is_ok()
            }
        });
        if !worked {
            self.line = None;
        }
        worked
    }
}

pub fn find(known: &[&str]) -> Vec<(String, Describe)> {
    let fits = |address: &str, line: &Line| {
        usb::numbers(address).is_some_and(|(maker, product)| way(maker, product, line.purpose, &line.features).is_some())
    };
    let mut seen = vec![];
    let mut found = usb::search(&[ROCCAT, TURTLE_BEACH], known, fits);
    // Two parts of one mouse could both fit.
    found.retain(|address| {
        let numbers = usb::numbers(address);
        let is_new = !seen.contains(&numbers);
        seen.push(numbers);
        is_new
    });
    found.into_iter().map(|address| (address, Box::new(connect) as Describe)).collect()
}

fn connect(address: String) -> Device {
    let (maker, product) = usb::numbers(&address).unwrap_or_default();
    let line = usb::look_at(&address);
    let way = line.as_ref().and_then(|line| way(maker, product, line.purpose, &line.features)).unwrap_or(Way::Usual);
    let name = name(maker, product, line.and_then(|line| line.product()));
    if way == Way::Saved {
        return roccat_saved::describe(address, name, product);
    }
    let to = address.clone();
    describe(name, Kind::Mouse, positions(way, product), Stream::start(address, move || Mouse { address: to, way, line: None }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgb = Rgb::hex(0xFF0102);
    const BLUE: Rgb = Rgb::hex(0x0304FF);
    const VENDOR: (u16, u16) = (0xFF01, 1);

    #[test]
    fn messages_match_the_ones_from_eruption() {
        assert_eq!(message(Way::Usual, &[RED, BLUE]), [0x0D, 0x0B, 0xFF, 1, 2, 3, 4, 0xFF, 0, 0, 0]);
        assert_eq!(message(Way::KovaAimo, &[RED, BLUE]), [0x0A, 0x08, 0xFF, 1, 2, 3, 4, 0xFF]);
        let wireless = message(Way::KainWireless, &[RED, BLUE]);
        assert_eq!(wireless.len(), 22);
        // Eruption starts its check byte at 0x32 and only counts the colors, which comes to the same thing.
        assert_eq!(wireless[10], [0xFF, 1, 2, 3, 4, 0xFF].iter().fold(0x32, |check, byte| check ^ byte));
        assert!(wireless[11..].iter().all(|byte| *byte == 0));
        let air = message(Way::KoneProAir, &[RED, BLUE]);
        assert_eq!(air[..9], [0, 0x10, 0x10, 0x0B, 0, 9, 0x64, 0x64, 0x64]);
        assert_eq!(air[10..], [0xFF, 1, 2, 3, 4, 0xFF]);
    }

    #[test]
    fn messages_match_the_ones_from_openrgb() {
        let mut colors = vec![Rgb::BLACK; 20];
        (colors[1], colors[10]) = (RED, BLUE);
        let aimo = message(Way::KoneAimo, &colors[..11]);
        assert_eq!((aimo.len(), &aimo[..2], &aimo[6..10], &aimo[42..]), (46, &[0x0D, 0x2E][..], &[0xFF, 1, 2, 0][..], &[3, 4, 0xFF, 0][..]));
        let xp = message(Way::KoneXp, &colors);
        assert_eq!((xp.len(), &xp[..2], &xp[8..14]), (122, &[0x0D, 0x7A][..], &[0xFF, 1, 2, 0xFF, 0xFF, 0xFF][..]));
        let burst = message(Way::BurstProAir, &[RED, BLUE, RED, BLUE]);
        assert_eq!(burst[..15], [0x06, 0x01, 0x4C, 0x06, 0x14, 1, 0xFF, 0xFF, 1, 2, 2, 0xFF, 3, 4, 0xFF]);
        assert_eq!(burst.len(), 30);
    }

    #[test]
    fn messages_match_the_ones_from_roccat_tools() {
        let four = [RED, BLUE, BLUE, RED];
        assert_eq!(message(Way::Talk, &four), [0x10, 0x10, 2, 1, 0xFF, 1, 2, 3, 4, 0xFF, 3, 4, 0xFF, 0xFF, 1, 2]);
        assert_eq!(message(Way::Talk, &four[..2]), [0x10, 0x10, 2, 1, 0xFF, 1, 2, 3, 4, 0xFF, 0, 0, 0, 0, 0, 0]);
        assert_eq!(message(Way::TalkOnce, &[RED]), [0x10, 0x10, 0xFF, 0xFF, 0xFF, 1, 1, 0, 1, 1, 0xFF, 1, 2, 0xFF, 1, 2]);
    }

    #[test]
    fn the_kone_xp_air_hears_who_its_for() {
        let colors = [RED, BLUE, RED, BLUE, RED];
        let (dongle, cable) = (Way::KoneXpAir { by_cable: false }, Way::KoneXpAir { by_cable: true });
        assert_eq!(message(dongle, &colors)[..11], [0x06, 0x01, 0x4D, 0x06, 0x15, 0, 0, 0, 0xFF, 1, 2]);
        assert_eq!(message(cable, &colors)[..3], [0x06, 0x00, 0x4D]);
        assert_eq!(message(cable, &colors)[20..], [0xFF, 1, 2, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(greeting(dongle)[6], [0x06, 0x01, 0x4E, 0x06, 0x04, 1, 1, 1, 0xFF]);
        assert!(greeting(cable).iter().all(|part| part[..2] == [0x06, 0x00]));
    }

    // Reports 4 to 8 hold profiles, buttons and macros, and 1B updates the mouse's own software.
    #[test]
    fn live_colors_never_touch_what_a_mouse_saves() {
        for (_, _, name, way) in KNOWN.iter().filter(|(.., way)| *way != Way::Saved) {
            let expected: &[u8] = match way {
                Way::BurstProAir | Way::KoneXpAir { .. } => &[0x06], // on these it's for every message, and the third byte says what
                Way::KainWireless => &[0x08],                        // and here the second and third
                Way::KoneProAir => &[0x00],
                _ => &[0x0A, 0x0D, 0x0E, 0x10],
            };
            for message in greeting(*way).into_iter().chain([message(*way, &[RED; 20])]) {
                assert!(expected.contains(&message[0]), "{name}: {message:02X?}");
            }
        }
    }

    #[test]
    fn mice_are_told_apart_by_the_messages_they_take() {
        let usual = [(0x04, 3), (0x06, 28), (0x0D, 11), (0x0E, 6)];
        let way = |product, features: &[(u8, usize)]| way(ROCCAT, product, VENDOR, features);
        assert_eq!(way(0x2D00, &usual), Some(Way::Usual));
        assert_eq!(way(0x2D42, &usual), Some(Way::Usual), "a model that's on no list");
        assert_eq!(way(0x2F42, &usual), None, "a keyboard");
        assert_eq!(way(0x2E27, &[(0x0D, 46), (0x0E, 6)]), Some(Way::KoneAimo));
        assert_eq!(way(0x2D42, &[(0x0D, 46), (0x0E, 6)]), Some(Way::KoneAimo));
        assert_eq!(way(0x2D42, &[(0x0D, 122), (0x0E, 6)]), Some(Way::KoneXp));
        assert_eq!(way(0x2CF1, &[(0x0A, 8), (0x0E, 6)]), Some(Way::KovaAimo));
        assert_eq!(way(0x2D5F, &[(0x08, 22)]), Some(Way::KainWireless));
        assert_eq!(way(0x2D5F, &usual), None, "the wrong part of the mouse");
        // The older ones have a 0D and 0E too, but those are for something else.
        let older = [(0x04, 3), (0x06, 43), (0x0D, 1028), (0x0E, 3), (0x10, 16)];
        assert_eq!(way(0x2E22, &older), Some(Way::Talk));
        assert_eq!(way(0x2DBE, &older), Some(Way::TalkOnce));
        assert_eq!(way(0x2D42, &older), Some(Way::TalkOnce));
        assert_eq!(way(0x2E24, &older), Some(Way::Saved));
        assert_eq!(way(0x2E22, &older[..2]), None);
        assert_eq!(way(0x2CED, &older), None, "the original Kone");
        assert_eq!(way(0x2D50, &[(0x04, 3), (0x06, 16)]), None, "a Kova[+] only has a few fixed colors");
    }

    #[test]
    fn wireless_mice_are_told_apart_by_their_parts() {
        assert_eq!(way(ROCCAT, 0x2C8E, (0xFF00, 1), &[]), Some(Way::KoneProAir));
        assert_eq!(way(ROCCAT, 0x2C8E, (1, 2), &[]), None);
        assert_eq!(way(ROCCAT, 0x2C92, (0xFF13, 1), &[]), Some(Way::KoneProAir));
        assert_eq!(way(ROCCAT, 0x2CA6, (1, 2), &[(0x06, 30)]), Some(Way::BurstProAir));
        assert_eq!(way(TURTLE_BEACH, 0x5017, (0xFF00, 1), &[(0x06, 30)]), Some(Way::KoneXpAir { by_cable: false }));
        assert_eq!(way(TURTLE_BEACH, 0x2D00, VENDOR, &[(0x0D, 11), (0x0E, 6)]), None, "not a mouse we know");
    }

    #[test]
    fn every_mouse_has_as_many_lights_as_its_message() {
        let lights = |product| {
            let (.., way) = KNOWN.iter().find(|(_, number, ..)| *number == product).unwrap();
            positions(*way, product).len()
        };
        assert_eq!([0x2D00, 0x2DD2, 0x2E27, 0x2C8B, 0x2CA6, 0x5017, 0x2E22, 0x2E4A, 0x2DBE].map(lights), [2, 1, 11, 20, 4, 5, 4, 2, 1]);
        for (_, product, name, way) in KNOWN {
            assert!(positions(way, product).iter().all(|(x, y)| (0.0..=1.0).contains(x) && (0.0..=1.0).contains(y)), "{name}");
        }
    }

    #[test]
    fn names_never_say_roccat_twice() {
        assert_eq!(name(ROCCAT, 0x2D00, Some("whatever".into())), "Roccat Kain 100 AIMO");
        assert_eq!(name(ROCCAT, 0x2D42, Some("ROCCAT Kain 120 AIMO".into())), "Roccat Kain 120 AIMO");
        assert_eq!(name(ROCCAT, 0x2D42, Some("Kain 120".into())), "Roccat Kain 120");
        assert_eq!(name(ROCCAT, 0x2D42, None), "Roccat mouse");
    }
}
