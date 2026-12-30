//! The math behind each effect. For any light (x is left to right, y is top to bottom, both 0 to 1) at any
//! moment, it answers: what color should this light be?
//!
//! To add your own effect, add a name to `Effect`, then add it to the lists below.

use std::f64::consts::PI;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const BLACK: Rgb = Rgb::hex(0x000000);
    pub const WHITE: Rgb = Rgb::hex(0xFFFFFF);

    pub const fn hex(code: u32) -> Rgb {
        Rgb { r: (code >> 16) as u8, g: (code >> 8) as u8, b: code as u8 }
    }

    /// True for colors so dark that a real light would look switched off.
    pub fn is_dark(self) -> bool {
        self.r as u32 + (self.g as u32) + (self.b as u32) < 24
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Effect {
    Solid,
    Breathing,
    ColorCycle,
    Rainbow,
    Aurora,
    Twinkle,
    Comet,
    Fire,
}

impl Effect {
    pub const ALL: [Effect; 8] = [
        Effect::Solid,
        Effect::Breathing,
        Effect::ColorCycle,
        Effect::Rainbow,
        Effect::Aurora,
        Effect::Twinkle,
        Effect::Comet,
        Effect::Fire,
    ];

    /// The name used in the settings file. Don't change these, or saved lighting gets forgotten.
    pub fn id(self) -> &'static str {
        match self {
            Effect::Solid => "Solid",
            Effect::Breathing => "Breathing",
            Effect::ColorCycle => "ColorCycle",
            Effect::Rainbow => "Rainbow",
            Effect::Aurora => "Aurora",
            Effect::Twinkle => "Twinkle",
            Effect::Comet => "Comet",
            Effect::Fire => "Fire",
        }
    }

    /// The name on its button.
    pub fn name(self) -> &'static str {
        if self == Effect::ColorCycle { "Cycle" } else { self.id() }
    }

    /// False for effects that bring their own colors.
    pub fn uses_color(self) -> bool {
        !matches!(self, Effect::ColorCycle | Effect::Rainbow | Effect::Fire)
    }

    /// Names other companies use for the same effect, for devices that run effects by themselves.
    pub fn built_in_names(self) -> &'static [&'static str] {
        match self {
            Effect::Breathing => &["Breathing", "Breathe", "Pulse"],
            Effect::ColorCycle => &["Spectrum Cycle", "Color Cycle", "Color Shift", "Cycle"],
            Effect::Rainbow => &["Rainbow Wave", "Rainbow", "Wave"],
            Effect::Comet => &["Comet"],
            Effect::Twinkle => &["Twinkle"],
            _ => &[],
        }
    }
}

/// Everything about how a device should be lit. Speed and brightness go from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub effect: Effect,
    pub color: Rgb,
    pub speed: f64,
    pub brightness: f64,
    /// Several colors that melt into each other, like a sunset. `None` means just use `color`.
    pub palette: Option<Arc<[Rgb]>>,
}

impl Look {
    pub fn new(effect: Effect, color: Rgb) -> Look {
        Look { effect, color, speed: 0.5, brightness: 1.0, palette: None }
    }

    pub fn off() -> Look {
        Look::new(Effect::Solid, Rgb::BLACK)
    }

    /// How fast it plays: a quarter speed up to 4 times speed.
    pub fn rate(&self) -> f64 {
        0.25 * 16f64.powf(self.speed)
    }

    pub fn at(&self, x: f64, y: f64, time: f64) -> Rgb {
        let mut chosen = self.color;
        if let Some(palette) = &self.palette {
            let drift = if self.effect == Effect::Solid { 0.0 } else { time * 0.05 };
            chosen = palette_at(palette, x * 0.7 + y * 0.25 - drift);
        }
        let color = match self.effect {
            Effect::Solid => chosen,
            Effect::Breathing => breathing(chosen, time),
            Effect::ColorCycle => from_hsv(time * 36.0, 1.0, 1.0),
            Effect::Rainbow => from_hsv((x * 0.9 - time * 0.2) * 360.0, 1.0, 1.0),
            Effect::Aurora => aurora(chosen, if self.palette.is_none() { 30.0 } else { 6.0 }, x, y, time),
            Effect::Twinkle => twinkle(chosen, x, y, time),
            Effect::Comet => comet(chosen, x, time),
            Effect::Fire => fire(x, y, time),
        };
        dim(color, self.brightness)
    }
}

// After the last color it goes back to the first.
fn palette_at(colors: &[Rgb], position: f64) -> Rgb {
    let spot = position.rem_euclid(1.0) * colors.len() as f64;
    let first = spot as usize;
    mix(colors[first % colors.len()], colors[(first + 1) % colors.len()], smooth(spot - first as f64))
}

// Fades down and back up every 4 seconds.
fn breathing(color: Rgb, time: f64) -> Rgb {
    dim(color, 0.05 + 0.95 * (0.5 - 0.5 * (time * PI / 2.0).cos()).powf(1.4))
}

// Slow waves that drift to the colors next to yours. A palette already has plenty of colors, so it drifts less.
fn aurora(color: Rgb, hue_drift: f64, x: f64, y: f64, time: f64) -> Rgb {
    let (hue, strength, brightness) = to_hsv(color);
    let drift = (x * 3.0 + time * 0.7).sin() + (y * 2.2 + x * 1.5 - time * 0.5).sin();
    let wave = 0.6 + 0.4 * (x * 5.0 - time * 0.9 + y * 2.0).sin();
    from_hsv(hue + drift * hue_drift, strength, brightness * wave)
}

// Each light sparkles on its own schedule over a dim background.
fn twinkle(color: Rgb, x: f64, y: f64, time: f64) -> Rgb {
    let seed = ((x * 127.1 + y * 311.7).sin() * 43758.5453).abs() % 1.0;
    let cycle = ((time / (2.5 + seed * 2.0) + seed) * PI * 2.0).sin();
    dim(color, 0.07 + 0.93 * cycle.max(0.0).powi(8))
}

// A bright head that flies left to right with a fading tail.
fn comet(color: Rgb, x: f64, time: f64) -> Rgb {
    let behind = time * 0.45 % 1.6 - x;
    let glow = if (0.0..0.55).contains(&behind) { (1.0 - behind / 0.55).powi(2) } else { 0.0 };
    dim(color, 0.03 + 0.97 * glow)
}

// Hotter near the bottom, with flickering noise.
fn fire(x: f64, y: f64, time: f64) -> Rgb {
    let noise = 0.5 + 0.25 * (x * 9.0 + time * 3.1).sin() + 0.25 * (x * 17.0 - time * 4.3 + y * 5.0).sin();
    let heat = (0.2 + 0.7 * y + (noise - 0.5) * 0.9).clamp(0.0, 1.0);
    Rgb { r: to_byte(heat * 1.7), g: to_byte((heat - 0.35) * 0.95), b: to_byte((heat - 0.92) * 1.2) }
}

// ---- Color math ----

pub fn to_byte(value: f64) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Turns a steady 0 to 1 into one that starts and stops gently.
pub fn smooth(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

/// All of a at 0, all of b at 1.
pub fn mix(a: Rgb, b: Rgb, amount: f64) -> Rgb {
    let blend = |a: u8, b: u8| (a as f64 + (b as f64 - a as f64) * amount) as u8;
    Rgb { r: blend(a.r, b.r), g: blend(a.g, b.g), b: blend(a.b, b.b) }
}

pub fn dim(c: Rgb, amount: f64) -> Rgb {
    let lower = |v: u8| to_byte(v as f64 / 255.0 * amount);
    Rgb { r: lower(c.r), g: lower(c.g), b: lower(c.b) }
}

/// Hue is 0 to 360. Strength and brightness are 0 to 1.
pub fn from_hsv(hue: f64, strength: f64, brightness: f64) -> Rgb {
    let hue = hue.rem_euclid(360.0);
    let channel = |offset: f64| {
        let k = (offset + hue / 60.0) % 6.0;
        to_byte(brightness - brightness * strength * k.min(4.0 - k).clamp(0.0, 1.0))
    };
    Rgb { r: channel(5.0), g: channel(3.0), b: channel(1.0) }
}

pub fn to_hsv(c: Rgb) -> (f64, f64, f64) {
    let (r, g, b) = (c.r as f64, c.g as f64, c.b as f64);
    let max = r.max(g).max(b);
    let range = max - r.min(g).min(b);
    let mut hue = 0.0;
    if range > 0.0 {
        hue = if max == r {
            (g - b) / range
        } else if max == g {
            (b - r) / range + 2.0
        } else {
            (r - g) / range + 4.0
        };
        hue = (hue * 60.0 + 360.0) % 360.0;
    }
    (hue, if max == 0.0 { 0.0 } else { range / max }, max / 255.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_survive_a_round_trip() {
        for code in [0xFF0000, 0x00FF7C, 0x0040FF, 0xFFC800, 0x808080, 0xFFFFFF, 0x000000, 0x9000FF] {
            let color = Rgb::hex(code);
            let (h, s, v) = to_hsv(color);
            assert_eq!(from_hsv(h, s, v), color, "{code:06X}");
        }
    }

    #[test]
    fn every_effect_works_everywhere() {
        let palette: Arc<[Rgb]> = Arc::new([Rgb::hex(0xFF4A00), Rgb::hex(0x8A1FE0)]);
        for effect in Effect::ALL {
            for palette in [None, Some(palette.clone())] {
                let look = Look { palette, ..Look::new(effect, Rgb::hex(0x00B4FF)) };
                for step in 0..2000 {
                    look.at((step % 21) as f64 / 20.0, (step % 7) as f64 / 6.0, step as f64 * 0.37);
                }
            }
        }
    }

    #[test]
    fn brightness_dims_and_off_is_black() {
        let look = Look { brightness: 0.5, ..Look::new(Effect::Solid, Rgb::WHITE) };
        assert_eq!(look.at(0.3, 0.3, 9.0), Rgb::hex(0x808080));
        assert_eq!(Look::off().at(0.5, 0.5, 1.0), Rgb::BLACK);
    }
}
