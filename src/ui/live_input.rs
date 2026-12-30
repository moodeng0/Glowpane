//! Notices key presses, clicks and mouse movement so the pictures can react to them. Windows only sends these to
//! Glowpane while its own window is in front, so it can't see what you type anywhere else. Nothing is saved:
//! each press is just a number that fades away.

use std::collections::{HashMap, HashSet};

use super::window::{Button, Event};

// Keys are known by their place on the keyboard (the "scan code"), so every language's layout works. Mouse
// buttons use numbers no key has.
pub const fn button_place(button: Button) -> i32 {
    match button {
        Button::Left => -1,
        Button::Right => -2,
        Button::Middle => -3,
        Button::Back => -4,
        Button::Forward => -5,
    }
}

#[derive(Default)]
pub struct LiveInput {
    is_on: bool,
    held: HashSet<i32>,
    levels: HashMap<i32, f64>,
    last_place: Option<(f32, f32)>,
    wheel_target: f64,
    /// How far the wheel has been turned, in clicks.
    pub wheel: f64,
    /// Which way the mouse is moving. It settles back to zero when you stop.
    pub slide: (f64, f64),
}

impl LiveInput {
    /// Switching this off forgets everything straight away.
    pub fn set_on(&mut self, on: bool) {
        if !on {
            *self = LiveInput::default();
        }
        self.is_on = on;
    }

    /// 1 while something is held down, fading to 0 after you let go.
    pub fn level_of(&self, place: i32) -> f64 {
        self.levels.get(&place).copied().unwrap_or(0.0)
    }

    pub fn notice(&mut self, event: &Event) {
        if !self.is_on {
            return;
        }
        match event {
            Event::Key { place, down, .. } => {
                self.press(*place); // Print Screen only sends "up", so count that as a press too
                if !down {
                    self.held.remove(place);
                }
            }
            Event::Down(button, _) => self.press(button_place(*button)),
            Event::Up(button) => {
                self.held.remove(&button_place(*button));
            }
            Event::Wheel(by) => self.wheel_target -= *by as f64,
            Event::Move(x, y) => {
                if let Some(last) = self.last_place.replace((*x, *y)) {
                    let (x, y) = (self.slide.0 + (x - last.0) as f64 * 0.1, self.slide.1 + (y - last.1) as f64 * 0.1);
                    let shrink = (14.0 / x.hypot(y).max(1e-9)).min(1.0);
                    self.slide = (x * shrink, y * shrink);
                }
            }
            // The key-up goes to another app now, so let go of everything.
            Event::Active(false) => {
                self.held.clear();
                self.last_place = None;
            }
            Event::Leave => self.last_place = None,
            _ => {}
        }
    }

    fn press(&mut self, place: i32) {
        self.held.insert(place);
        self.levels.insert(place, 1.0);
    }

    pub fn advance(&mut self, seconds: f64) {
        let fade = (-seconds * 9.0).exp();
        let held = &self.held;
        self.levels.retain(|place, level| {
            if !held.contains(place) {
                *level *= fade;
            }
            *level >= 0.02
        });
        let settle = (-seconds * 6.0).exp();
        self.slide = (self.slide.0 * settle, self.slide.1 * settle);
        self.wheel += (self.wheel_target - self.wheel) * (1.0 - (-seconds * 16.0).exp());
    }
}

/// Bits 16 to 23 of what Windows sends are the key's place. Bit 24 marks the "extra" keys, such as the arrows and
/// right Ctrl.
pub fn key_from(details: isize) -> i32 {
    let place = (details >> 16) as i32 & 0xFF;
    let is_extra = details & (1 << 24) != 0 && place != 0x36; // right Shift is sometimes marked by mistake
    if is_extra { 0xE000 | place } else { place }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_stays_lit_while_held_and_then_fades() {
        let mut input = LiveInput::default();
        input.set_on(true);
        let key = |down| Event::Key { key: Default::default(), place: 0x1E, down, shift: false, ctrl: false };
        input.notice(&key(true));
        input.advance(5.0);
        assert_eq!(input.level_of(0x1E), 1.0);
        input.notice(&key(false));
        input.advance(0.1);
        assert!((0.3..0.5).contains(&input.level_of(0x1E)));
        input.advance(1.0);
        assert_eq!(input.level_of(0x1E), 0.0);
    }

    #[test]
    fn nothing_is_noticed_while_switched_off() {
        let mut input = LiveInput::default();
        input.notice(&Event::Down(Button::Left, false));
        assert_eq!(input.level_of(button_place(Button::Left)), 0.0);
    }

    #[test]
    fn arrows_are_told_apart_from_the_number_pad() {
        assert_eq!(key_from(0x0148_0001), 0xE048);
        assert_eq!(key_from(0x0048_0001), 0x48);
        assert_eq!(key_from(0x0136_0001), 0x36);
    }
}
