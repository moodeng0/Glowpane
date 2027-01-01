//! One device with lights, and how it should look.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::effects::{Effect, Look, Rgb, mix, smooth};

/// What sort of thing a device is. The order matches OpenRGB's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Motherboard,
    Memory,
    GraphicsCard,
    Cooler,
    LedStrip,
    Keyboard,
    Mouse,
    MouseMat,
    Headset,
    HeadsetStand,
    Gamepad,
    Light,
    Speaker,
    Virtual,
    Storage,
    Case,
    Microphone,
    Accessory,
    Keypad,
    Laptop,
    Monitor,
    Other,
}

impl Kind {
    const ALL: [Kind; 22] = [
        Kind::Motherboard,
        Kind::Memory,
        Kind::GraphicsCard,
        Kind::Cooler,
        Kind::LedStrip,
        Kind::Keyboard,
        Kind::Mouse,
        Kind::MouseMat,
        Kind::Headset,
        Kind::HeadsetStand,
        Kind::Gamepad,
        Kind::Light,
        Kind::Speaker,
        Kind::Virtual,
        Kind::Storage,
        Kind::Case,
        Kind::Microphone,
        Kind::Accessory,
        Kind::Keypad,
        Kind::Laptop,
        Kind::Monitor,
        Kind::Other,
    ];

    pub fn from_number(number: i32) -> Kind {
        usize::try_from(number).ok().and_then(|n| Kind::ALL.get(n)).copied().unwrap_or(Kind::Other)
    }
}

/// A lighting mode that is built into a device.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mode {
    pub index: i32,
    pub name: String,
    pub value: i32,
    pub flags: u32,
    pub speed_min: u32,
    pub speed_max: u32,
    pub brightness_min: u32,
    pub brightness_max: u32,
    pub colors_min: u32,
    pub colors_max: u32,
    pub speed: u32,
    pub brightness: u32,
    pub direction: u32,
    pub color_mode: u32,
    pub colors: Vec<Rgb>,
}

impl Mode {
    pub const HAS_SPEED: u32 = 1 << 0;
    pub const HAS_BRIGHTNESS: u32 = 1 << 4;
    pub const HAS_PER_LIGHT_COLOR: u32 = 1 << 5;
    pub const HAS_OWN_COLOR: u32 = 1 << 6;
    pub const SAVES_AUTOMATICALLY: u32 = 1 << 9;

    pub fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }
}

/// A group of lights on a device, such as one fan header.
#[derive(Clone, Debug)]
pub struct Zone {
    pub index: i32,
    pub name: String,
    pub light_count: i32,
    pub min: i32,
    pub max: i32,
}

impl Zone {
    /// True for headers where only you know how many lights are plugged in.
    pub fn can_resize(&self) -> bool {
        self.min != self.max
    }
}

pub struct Device {
    pub index: u32,
    pub name: String,
    pub kind: Kind,
    pub modes: Vec<Mode>,
    pub zones: Vec<Zone>,
    /// Where each light sits, from 0 to 1 across and down.
    pub positions: Vec<(f64, f64)>,
    pub active_mode: i32,
    pub first_color: Rgb,
    /// A name that stays the same between runs, used to remember this device's look.
    pub key: String,
    /// Where OpenRGB says it is, so we don't find the same device twice.
    pub location: String,
    /// How it should look. The window changes this and the engine reads it, so they take turns.
    pub state: Mutex<State>,
    /// Set if Glowpane talks to it without OpenRGB.
    pub direct: Option<Box<dyn Direct>>,
}

/// Makes the device at an address.
pub type Describe = Box<dyn FnOnce(String) -> Device>;

/// A device that Glowpane talks to by itself.
pub trait Direct: Send + Sync {
    /// Where Windows says it's plugged in, or where it is on your Wi-Fi.
    fn address(&self) -> &str;

    /// Sends a look the device can show, without waiting for it to arrive. Only for ones without live colors.
    fn show(&self, _device: &Device, _look: &Look) {}

    /// Sends one color per light, without waiting for them to arrive. Only for ones with live colors.
    fn play(&self, _colors: Vec<Rgb>) {}

    /// Glowpane is closing and the lights should be off. The last colors sent were black, which is enough for most.
    fn turn_off(&self) {}
}

#[derive(Default)]
pub struct State {
    // The newest look is last. It covers the ones before it from left to right. Under the first one is darkness.
    layers: Vec<Layer>,
    /// The last look you finished choosing.
    pub settled: Option<Look>,
    pub last_sent: Option<Look>,
    /// True if the last thing we sent wasn't moving, so there's no need to send it again.
    pub was_still: bool,
    pub sent_at: Option<Instant>,
    /// When we last told it that we choose the colors.
    pub took_over_at: Option<Instant>,
    last_turn: Option<Instant>,
}

#[derive(Clone)]
struct Layer {
    look: Look,
    /// What this device makes of it.
    shown: Look,
    time: f64,
    /// 0 is hidden, 1 covers everything, and below 0 it's still waiting its turn.
    progress: f64,
    fade_seconds: f64,
}

/// A copy of what a device shows at one moment, for working out lots of colors in a row.
#[derive(Clone, Default)]
pub struct Shown(Vec<Layer>);

impl Shown {
    /// The color at a spot on the device. Both numbers go from 0 to 1.
    pub fn at(&self, x: f64, y: f64) -> Rgb {
        color_of(&self.0, x, y)
    }
}

fn color_of(layers: &[Layer], x: f64, y: f64) -> Rgb {
    let Some((top, under)) = layers.split_last() else { return Rgb::BLACK };
    if top.progress >= 1.0 {
        return top.shown.at(x, y, top.time);
    }
    const SOFTNESS: f64 = 0.8; // how wide the melting edge is
    let covered = ((top.progress * (1.0 + SOFTNESS) - x) / SOFTNESS).clamp(0.0, 1.0);
    let below = if covered < 1.0 { color_of(under, x, y) } else { Rgb::BLACK };
    if covered <= 0.0 { below } else { mix(below, top.shown.at(x, y, top.time), smooth(covered)) }
}

impl Device {
    pub fn light_count(&self) -> usize {
        self.positions.len()
    }

    pub fn has_headers(&self) -> bool {
        self.zones.iter().any(Zone::can_resize)
    }

    fn find(&self, name: &str) -> Option<&Mode> {
        self.modes.iter().find(|m| m.name.eq_ignore_ascii_case(name))
    }

    /// The mode where we choose every color ourselves.
    pub fn custom_mode(&self) -> Option<&Mode> {
        self.find("Direct").or_else(|| self.find("Custom")).or_else(|| self.find("Static"))
    }

    /// True if we can send colors many times a second. Some devices save every color to their own memory,
    /// which wears out, so those only get a color once you've finished choosing.
    pub fn has_live_colors(&self) -> bool {
        self.custom_mode().is_some_and(|m| m.name != "Static" && !m.has(Mode::SAVES_AUTOMATICALLY))
    }

    pub fn built_in(&self, effect: Effect) -> Option<&Mode> {
        effect.built_in_names().iter().find_map(|name| self.find(name))
    }

    /// True if it plays its own effects and has no way to pick a color.
    pub fn only_has_effects(&self) -> bool {
        self.direct.is_some() && self.custom_mode().is_none()
    }

    /// True if this device can play the effect, either from us or by itself.
    pub fn can_show(&self, effect: Effect) -> bool {
        (effect == Effect::Solid && !self.only_has_effects()) || self.has_live_colors() || self.built_in(effect).is_some()
    }

    /// What the device can really show of a look. Without live colors that's one color at a time, and just a
    /// solid one if it doesn't have the effect built in.
    pub fn simplify(&self, look: &Look) -> Look {
        if self.has_live_colors() {
            look.clone()
        } else if self.built_in(look.effect).is_some() {
            Look { palette: None, ..look.clone() }
        } else {
            Look { brightness: look.brightness, ..Look::new(Effect::Solid, look.color) }
        }
    }

    // ---- How it should look ----

    pub fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|broken| broken.into_inner())
    }

    /// The newest look, even while a slider is still moving. `None` means "leave it alone".
    pub fn look(&self) -> Option<Look> {
        self.lock().look().cloned()
    }

    /// How far along the animation is.
    pub fn time(&self) -> f64 {
        self.lock().layers.last().map_or(0.0, |top| top.time)
    }

    /// What the device makes of its newest look.
    pub fn shown_look(&self) -> Option<Look> {
        self.lock().layers.last().map(|top| top.shown.clone())
    }

    pub fn shown(&self) -> Shown {
        Shown(self.lock().layers.clone())
    }

    /// Fading melts into the look instead of jumping. `time` is where in the animation to start. Leave it out
    /// to carry on from here.
    pub fn set_look(&self, look: Look, is_final: bool, fade: bool, time: Option<f64>) {
        let is_live = self.has_live_colors();
        let mut state = self.lock();
        // If it can't show this at all, it stays the way it is.
        let shown = match state.layers.last() {
            Some(top) if !self.can_show(look.effect) && self.only_has_effects() => top.shown.clone(),
            _ => self.simplify(&look),
        };
        if is_final {
            state.settled = Some(look.clone());
        }
        let time = time.or(state.layers.last().map(|top| top.time)).unwrap_or(0.0);
        match state.layers.last_mut() {
            // Nothing new to show, so let any fade carry on.
            Some(top) if top.look == look => top.time = time,
            _ => {
                let fades = fade && is_live;
                if !fades {
                    state.layers.clear();
                }
                let progress = if fades { 0.0 } else { 1.0 };
                state.layers.push(Layer { look, shown, time, progress, fade_seconds: 0.7 });
            }
        }
    }

    /// Lights up from darkness. `wait` is how many seconds to stay dark first, so devices can light up one
    /// after another.
    pub fn arrive(&self, look: Look, wait: f64) {
        self.set_look(look, true, false, None);
        if self.has_live_colors() {
            const SECONDS: f64 = 1.2;
            if let Some(top) = self.lock().layers.last_mut() {
                (top.time, top.progress, top.fade_seconds) = (0.0, -wait / SECONDS, SECONDS);
            }
        }
    }

    /// Records what the device already shows, without sending anything.
    pub fn assume_look(&self, look: Look) {
        self.set_look(look.clone(), true, false, None);
        self.lock().last_sent = Some(look);
    }

    /// Carries on from an older copy of the same device, after the list was loaded again.
    pub fn continue_from(&self, old: &Device) {
        let (layers, last_sent) = {
            let old = old.lock();
            (old.layers.clone(), old.last_sent.clone())
        };
        let is_live = self.has_live_colors();
        let mut state = self.lock();
        state.settled = layers.last().map(|top| top.look.clone());
        state.layers = layers;
        // The ones we talk to ourselves know what they have already. If they were just plugged in another way, the
        // last look may never have arrived.
        if !is_live && self.direct.is_none() {
            state.last_sent = last_sent;
        }
    }

    /// True if enough time has passed to send to this device again. RAM lights share a slow connection with
    /// other parts of the motherboard, so leave gaps.
    pub fn take_turn(&self) -> bool {
        let gap = Duration::from_millis(if self.kind == Kind::Memory { 90 } else { 0 });
        let mut state = self.lock();
        if state.last_turn.is_some_and(|last| last.elapsed() < gap) {
            return false;
        }
        state.last_turn = Some(Instant::now());
        true
    }
}

impl State {
    pub fn look(&self) -> Option<&Look> {
        self.layers.last().map(|top| &top.look)
    }

    pub fn is_fading(&self) -> bool {
        self.layers.last().is_some_and(|top| top.progress < 1.0)
    }

    /// True if it's time to tell the device that we choose the colors. A motherboard can go back to its own rainbow
    /// without telling anyone, for example after sleep. Then it keeps flashing between that and our colors, so it's
    /// told again every now and then.
    pub fn must_take_over(&self, kind: Kind, again: Duration) -> bool {
        self.took_over_at.is_none_or(|at| kind == Kind::Motherboard && at.elapsed() >= again)
    }

    /// Moves the animation and any fade along.
    pub fn advance(&mut self, seconds: f64) {
        for i in (0..self.layers.len()).rev() {
            let layer = &mut self.layers[i];
            layer.time += seconds * layer.look.rate();
            layer.progress = (layer.progress + seconds / layer.fade_seconds).min(1.0);
            if layer.progress >= 1.0 {
                self.layers.drain(..i); // fully covered, so forget what's under it
                return;
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A made-up device for tests.
    pub fn device(kind: Kind, modes: &[(&str, u32)]) -> Device {
        Device {
            index: 0,
            name: "Test".into(),
            kind,
            modes: modes.iter().enumerate().map(|(i, (name, flags))| Mode { index: i as i32, name: name.to_string(), flags: *flags, ..Default::default() }).collect(),
            zones: vec![],
            positions: vec![(0.0, 0.5), (0.5, 0.5), (1.0, 0.5)],
            active_mode: 0,
            first_color: Rgb::BLACK,
            key: "Test".into(),
            location: String::new(),
            state: Mutex::default(),
            direct: None,
        }
    }

    #[test]
    fn devices_that_save_every_color_are_never_live() {
        assert!(device(Kind::Keyboard, &[("Direct", Mode::HAS_PER_LIGHT_COLOR)]).has_live_colors());
        assert!(!device(Kind::Mouse, &[("Static", Mode::HAS_OWN_COLOR)]).has_live_colors());
        assert!(!device(Kind::Mouse, &[("Custom", Mode::SAVES_AUTOMATICALLY)]).has_live_colors());
        assert!(!device(Kind::Mouse, &[]).has_live_colors());
    }

    #[test]
    fn a_fade_goes_from_left_to_right_and_then_forgets_the_old_look() {
        let d = device(Kind::Keyboard, &[("Direct", 0)]);
        d.set_look(Look::new(Effect::Solid, Rgb::hex(0xFF0000)), true, false, None);
        d.set_look(Look::new(Effect::Solid, Rgb::hex(0x0000FF)), true, true, None);
        assert_eq!(d.shown().at(0.0, 0.5), Rgb::hex(0xFF0000));
        d.lock().advance(0.35);
        let shown = d.shown();
        assert!(shown.at(0.0, 0.5).b > 200, "the left side should be nearly done");
        assert_eq!(shown.at(1.0, 0.5), Rgb::hex(0xFF0000), "the right side should still be waiting");
        assert!(d.lock().is_fading());
        d.lock().advance(1.0);
        assert!(!d.lock().is_fading());
        assert_eq!(d.lock().layers.len(), 1);
        assert_eq!(d.shown().at(1.0, 0.5), Rgb::hex(0x0000FF));
    }

    #[test]
    fn only_a_motherboard_is_taken_over_again() {
        let (now, later) = (Duration::ZERO, Duration::from_secs(60));
        // What it seemed to show when it was found doesn't count: it may be playing an effect of its own.
        let mut state = State { last_sent: Some(Look::off()), ..Default::default() };
        assert!(state.must_take_over(Kind::Keyboard, later) && state.must_take_over(Kind::Motherboard, later));
        state.took_over_at = Some(Instant::now());
        assert!(!state.must_take_over(Kind::Motherboard, later) && state.must_take_over(Kind::Motherboard, now));
        assert!(!state.must_take_over(Kind::Keyboard, now));
    }

    #[test]
    fn devices_without_live_colors_never_fade() {
        let d = device(Kind::Mouse, &[("Static", Mode::HAS_OWN_COLOR), ("Breathing", 0)]);
        d.set_look(Look::new(Effect::Rainbow, Rgb::hex(0x112233)), true, true, None);
        assert!(!d.lock().is_fading());
        assert_eq!(d.shown().at(0.5, 0.5), Rgb::hex(0x112233)); // no rainbow of its own, so a solid color
        assert!(d.can_show(Effect::Breathing) && !d.can_show(Effect::Rainbow));
    }
}
