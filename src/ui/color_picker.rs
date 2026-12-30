//! The square, rainbow strip, code box and quick colors.

use super::canvas::*;
use super::widgets::*;
use super::window::Cursor;
use crate::lighting::effects::{Rgb, from_hsv, to_hsv};
use crate::settings::read_color;

const QUICK_COLORS: [(&str, u32); 8] = [
    ("Red", 0xFF0000),
    ("Orange", 0xFF5A00),
    ("Yellow", 0xFFC800),
    ("Green", 0x00FF3C),
    ("Cyan", 0x00E5FF),
    ("Blue", 0x0040FF),
    ("Purple", 0x9000FF),
    ("White", 0xFFFFFF),
];

const SQUARE: f32 = 116.0;
const STRIP: f32 = 20.0;
const CODE: f32 = 36.0;
const SWATCH: f32 = 26.0;
const GAP: f32 = 12.0;

/// A color stored as hue (0 to 360), strength and brightness (0 to 1).
pub struct ColorPicker {
    hue: f64,
    strength: f64,
    brightness: f64,
}

/// A color you picked. It isn't final while you're still dragging.
pub struct Picked {
    pub color: Rgb,
    pub is_final: bool,
}

impl ColorPicker {
    pub const HEIGHT: f32 = SQUARE + GAP + STRIP + GAP + CODE + GAP + SWATCH;

    pub fn new() -> ColorPicker {
        ColorPicker { hue: 0.0, strength: 1.0, brightness: 1.0 }
    }

    pub fn color(&self) -> Rgb {
        from_hsv(self.hue, self.strength, self.brightness)
    }

    /// Moves the picker to a color without changing any lights.
    pub fn set_color(&mut self, color: Rgb) {
        if color == self.color() {
            return;
        }
        let (hue, strength, brightness) = to_hsv(color);
        if strength > 0.0 {
            self.hue = hue; // grays have no hue, so keep the last one
        }
        (self.strength, self.brightness) = (strength, brightness);
    }

    pub fn frame(&mut self, ui: &mut Ui, x: f32, y: f32, width: f32, enabled: bool) -> Option<Picked> {
        let fade = std::mem::replace(&mut ui.c.fade, if enabled { 1.0 } else { 0.35 });
        let mut picked = None;
        let mut announce = |color: Rgb, is_final: bool| picked = Some(Picked { color, is_final });

        // Big square: left-right is how strong the color is, up-down is brightness
        let square = rect(x, y, width, SQUARE);
        let (at, touch) = ui.drag(id("square"), square, Cursor::Cross, enabled);
        if let Some((across, down)) = at {
            (self.strength, self.brightness) = (across, 1.0 - down);
        }
        let (steps_x, steps_y, let_go) = ui.arrows(touch);
        self.strength = (self.strength + steps_x * 0.02).clamp(0.0, 1.0);
        self.brightness = (self.brightness - steps_y * 0.02).clamp(0.0, 1.0);
        if at.is_some() || steps_x != 0.0 || steps_y != 0.0 {
            announce(self.color(), false);
        }
        if touch.let_go || let_go {
            announce(self.color(), true);
        }

        // Rainbow strip: which color
        let strip = rect(x, square.bottom() + GAP, width, STRIP);
        let (at, touch) = ui.drag(id("strip"), strip, Cursor::Hand, enabled);
        if let Some((across, _)) = at {
            self.hue = across * 360.0;
        }
        let (steps, _, let_go) = ui.arrows(touch);
        self.hue = (self.hue + steps * 3.0).clamp(0.0, 360.0);
        if at.is_some() || steps != 0.0 {
            announce(self.color(), false);
        }
        if touch.let_go || let_go {
            announce(self.color(), true);
        }

        // Drawing the square and strip
        let clear_white = Color::WHITE.alpha(0);
        ui.c.fill(square, 8.0, Color::from(from_hsv(self.hue, 1.0, 1.0)));
        ui.c.fill(square, 8.0, Paint::Line((x, 0.0), (x + width, 0.0), &[(0.0, Color::WHITE), (1.0, clear_white)]));
        ui.c.fill(square, 8.0, Paint::Line((0.0, y), (0.0, square.bottom()), &[(0.0, Color::CLEAR), (1.0, Color::BLACK)]));
        let knob = (x + self.strength as f32 * width, y + (1.0 - self.brightness as f32) * SQUARE);
        ui.c.ring(knob, 8.3, 8.3, Color::argb(0x50000000), 4.5);
        ui.c.ring(knob, 7.5, 7.5, Color::WHITE, 3.0);

        let rainbow = [0xFF0000, 0xFFFF00, 0x00FF00, 0x00FFFF, 0x0000FF, 0xFF00FF, 0xFF0000];
        let stops: Vec<_> = rainbow.iter().enumerate().map(|(i, code)| (i as f32 / 6.0, Color::hex(*code))).collect();
        ui.c.fill(rect(x, strip.y + 4.0, width, 12.0), 6.0, Paint::Line((x, 0.0), (x + width, 0.0), &stops));
        let knob = (x + self.hue as f32 / 360.0 * width, strip.y + STRIP / 2.0);
        let shadow = [(0.0, Color::argb(0x90000000)), (0.7, Color::argb(0x70000000)), (1.0, Color::CLEAR)];
        ui.c.oval(knob, 13.5, 13.5, Paint::Round(knob, 13.5, 13.5, &shadow));
        ui.c.oval(knob, 10.0, 10.0, Color::WHITE);

        // Type a color code
        let code = rect(x, strip.bottom() + GAP, CODE, CODE);
        let field = rect(x + CODE + 10.0, code.y, width - CODE - 10.0, CODE).grow(-1.0);
        ui.c.soft_shadow(code);
        ui.c.soft_shadow(field);
        ui.c.fill(code, 6.0, Color::from(self.color()));
        let now = self.color();
        let text = format!("#{:02X}{:02X}{:02X}", now.r, now.g, now.b);
        let look = BoxLook { font: font(Face::Text, 14.0), padding: 12.0, back: CONTROL, most: 7 };
        if let Typed::Enter(typed) | Typed::Left(typed) = ui.text_box(id("code"), field, look, &text, enabled)
            && let Some(color) = read_color(&typed).filter(|_| typed.trim().trim_start_matches('#').len() == 6)
            && color != now
        {
            self.set_color(color);
            announce(self.color(), true);
        }

        // Quick colors
        let across = (width + 6.0) / QUICK_COLORS.len() as f32;
        for (i, (name, hex)) in QUICK_COLORS.iter().enumerate() {
            let area = rect(x + across * i as f32, code.bottom() + GAP, across - 6.0, SWATCH);
            let number = id("swatch") + i as u32 * 2;
            let touch = ui.touch(number, area, enabled);
            ui.point_with(touch, Cursor::Hand);
            ui.tip(number, touch, name);
            ui.c.soft_shadow(area.grow(-2.0));
            ui.c.fill(area.grow(-2.0), 5.0, Color::hex(*hex));
            if touch.hover {
                ui.c.border(area, 6.0, Color::WHITE, 2.0);
            }
            if touch.clicked {
                self.set_color(Rgb::hex(*hex));
                announce(self.color(), true);
            }
        }
        ui.c.fade = fade;
        picked
    }
}
