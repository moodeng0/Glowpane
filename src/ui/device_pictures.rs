//! Draws a picture of a device, lit the same way as the real one.

use std::f32::consts::TAU;

use super::canvas::*;
use super::keyboard_layout::{KeySpot, Layout, Rows};
use super::live_input::{LiveInput, button_place};
use super::window::Button;
use crate::lighting::device::{Device, Kind, Shown};
use crate::lighting::effects::{Rgb, mix};

const DARK: Rgb = Rgb::hex(0x39343B);
const PRESSED: Rgb = Rgb::hex(0xD8D2D7); // for unlit keys and buttons while you hold them
const HOLE: Color = Color::hex(0x0D0B0E);
const GOLD: Color = Color::hex(0x9C844E);
const OUTLINE: Color = Color::hex(0x453F48);
const SEAM: Color = Color::hex(0x0F0D10);
const SHINE: Color = Color::argb(0x30FFFFFF);
const BODY: [(f32, Color); 2] = [(0.0, Color::hex(0x2E2A31)), (1.0, Color::hex(0x171419))];
const CAP: [(f32, Color); 2] = [(0.0, Color::argb(0xB82C282F)), (1.0, Color::argb(0xCC1A171C))];
const BACKDROP: [(f32, Color); 2] = [(0.0, Color::hex(0x242026)), (1.0, Color::hex(0x121014))];

// Colors from the top of an area to the bottom.
fn down(area: Rect, stops: &[(f32, Color)]) -> Paint<'_> {
    Paint::Line((0.0, area.y), (0.0, area.bottom()), stops)
}

/// The moving parts of one picture.
#[derive(Default)]
pub struct Movement {
    pop: f64,
    lean: (f64, f64),
    fan_speed: f64,
    fan_angle: f64,
}

fn approach(now: f64, target: f64, amount: f64) -> f64 {
    let next = target + (now - target) * (-amount).exp();
    if (target - next).abs() < 0.002 { target } else { next }
}

impl Movement {
    /// `pop` is how far the device should stick out, from 0 to 1. `lean` is where the cursor is, from -1 to 1 each
    /// way, with 0 in the middle.
    pub fn advance(&mut self, seconds: f64, pop: f64, lean: (f64, f64), spin_fans: bool) {
        self.pop = approach(self.pop, pop, seconds * 12.0);
        self.lean = (approach(self.lean.0, lean.0, seconds * 9.0), approach(self.lean.1, lean.1, seconds * 9.0));
        // Fans take a moment to speed up and slow down.
        self.fan_speed = approach(self.fan_speed, spin_fans as i32 as f64, seconds * 1.8);
        self.fan_angle = (self.fan_angle + self.fan_speed * 290.0 * seconds) % 360.0;
    }

    /// True while the device is sticking out of its frame.
    pub fn is_popped(&self) -> bool {
        self.pop > 0.0
    }
}

pub struct Picture<'a> {
    pub c: &'a mut Canvas,
    pub device: &'a Device,
    /// What the lights show now. `None` is dark.
    pub shown: Option<Shown>,
    pub input: &'a LiveInput,
    pub layout: &'a Layout,
    pub movement: &'a Movement,
}

impl Picture<'_> {
    fn color_at(&self, x: f32, y: f32) -> Rgb {
        self.shown.as_ref().map_or(Rgb::BLACK, |shown| shown.at(x as f64, y as f64))
    }

    fn light(&self, x: f32, y: f32) -> Color {
        let color = self.color_at(x, y);
        if color.is_dark() { DARK.into() } else { color.into() }
    }

    pub fn draw(&mut self, area: Rect) {
        let (w, h) = (area.w, area.h);
        if w < 40.0 || h < 40.0 {
            return;
        }
        let pop = self.movement.pop as f32;
        let is_keyboard = matches!(self.device.kind, Kind::Keyboard | Kind::Keypad | Kind::Laptop);
        self.c.push_shift(area.x, area.y);
        let frame = rect(0.0, 0.0, w, h);
        self.c.fill(frame, 6.0, down(frame, &BACKDROP));

        // Three soft blobs, so effects that move also move the light behind the device.
        for i in 0..3 {
            let x = 0.2 + i as f32 * 0.3;
            let color: Color = self.color_at(x, 0.5).into();
            let glow = [(0.0, color.alpha((100.0 + 55.0 * pop) as u8)), (1.0, color.alpha(0))];
            self.c.fill(frame, 6.0, Paint::Round((w * x, h * 0.55), w * 0.42, h * 0.85, &glow));
        }

        // Light on the desk in front of it.
        let desk: Color = self.color_at(0.5, 0.9).into();
        let pool = [(0.0, desk.alpha(90)), (1.0, desk.alpha(0))];
        self.c.oval((w / 2.0, h * 0.94), w * 0.4, h * 0.06, Paint::Round((w / 2.0, h * 0.94), w * 0.4, h * 0.06, &pool));

        // A popped device can reach past the edge of its frame.
        if pop > 0.0 {
            let shadow = [(0.0, Color::BLACK.alpha((170.0 * pop) as u8)), (1.0, Color::CLEAR)];
            let (middle, across, tall) = ((w / 2.0, h * 0.9), w * if is_keyboard { 0.46 } else { 0.3 }, h * 0.13);
            self.c.oval(middle, across, tall, Paint::Round(middle, across, tall, &shadow));
        }
        let lean = (self.movement.lean.0 as f32, self.movement.lean.1 as f32);
        self.c.push_shift(lean.0 * pop * 7.0, lean.1 * pop * 5.0 - pop * if is_keyboard { 7.0 } else { 12.0 });
        let size = 1.0 + pop * if is_keyboard { 0.09 } else { 0.2 };
        self.c.push_scale(size, size, (w / 2.0, h / 2.0));
        match self.device.kind {
            Kind::Keyboard | Kind::Keypad | Kind::Laptop => self.keyboard(w, h),
            Kind::Mouse => self.mouse(w, h),
            Kind::Motherboard if !self.device.has_headers() => self.motherboard(w, h),
            Kind::Motherboard | Kind::Cooler | Kind::Case => self.fans(w, h),
            Kind::Memory => self.memory(w, h),
            Kind::GraphicsCard => self.graphics_card(w, h),
            Kind::Headset | Kind::HeadsetStand => self.headset(w, h),
            Kind::MouseMat => self.mouse_mat(w, h),
            Kind::Light if self.device.light_count() == 1 => self.bulb(w, h),
            _ => self.strip(w, h),
        }
        self.c.pop_move();
        self.c.pop_move();
        self.c.pop_move();
    }

    fn body(&self, area: Rect, round: f32) {
        self.c.fill(area, round, down(area, &BODY));
        self.c.outline(area, round, OUTLINE, 1.0);
    }

    // Light that falls on whatever is around something lit, in the colors it has there.
    fn spill(&self, area: Rect, round: f32, reach: f32) {
        let colors = [0.0, 0.17, 0.33, 0.5, 0.67, 0.83, 1.0].map(|x| {
            let color = self.color_at(x, 0.5);
            (x, Color::from(color).alpha(if color.is_dark() { 0 } else { 255 }))
        });
        self.c.halo(area, round, &colors, reach);
    }

    // A frosted light bar, where the colors blend into each other.
    fn bar(&self, area: Rect, pieces: usize, corners: Option<f32>) {
        let colors: Vec<_> = (0..pieces).map(|i| (i as f32 + 0.5) / pieces as f32).map(|x| (x, self.light(x, 0.5))).collect();
        let round = corners.unwrap_or(area.w.min(area.h) * 0.45);
        self.c.fill(area, round, Paint::Line((area.x, 0.0), (area.right(), 0.0), &colors));
        if corners.is_none() {
            let shine: Vec<_> = (0..pieces)
                .map(|i| (i as f32 + 0.5) / pieces as f32)
                .map(|x| (x, self.color_at(x, 0.5)))
                .map(|(x, c)| (x, Color::WHITE.alpha(c.r.max(c.g).max(c.b) / 10)))
                .collect();
            for inset in [0.18, 0.26, 0.34, 0.42] {
                let core = area.grow(-area.h * inset); // brightest where the lights are
                self.c.fill(core, core.h / 2.0, Paint::Line((area.x, 0.0), (area.right(), 0.0), &shine));
            }
        }
        self.c.line((area.x + round, area.y + 1.0), (area.right() - round, area.y + 1.0), SHINE, 1.0);
    }

    // ---- Keyboard ----

    fn keyboard(&mut self, w: f32, h: f32) {
        // Guess the size from the number of lights: compact, no number pad, or full size. Keyboards with only a
        // few big zones are nearly always full size.
        let lights = self.device.light_count();
        let (has_arrows, has_numbers) = (!(40..75).contains(&lights), !(40..98).contains(&lights));
        let first = if has_arrows { 0 } else { 1 }; // small keyboards have no F keys
        let rows = (6 - first) as f32;
        let across = 15.0 + if has_arrows { 3.25 } else { 0.0 } + if has_numbers { 4.25 } else { 0.0 };
        let unit = (w * 0.86 / across).min(h * 0.76 / rows);
        let (left, top, pad) = ((w - unit * across) / 2.0, (h - unit * rows) / 2.0, unit * 0.38);

        let body = rect(left - pad, top - pad, unit * across + pad * 2.0, unit * rows + pad * 2.0);
        self.spill(body, 8.0, unit * 0.8);
        self.body(body, 8.0);
        self.c.line((body.x + 9.0, body.y + 1.2), (body.right() - 9.0, body.y + 1.2), SHINE, 1.0);

        let layout = self.layout;
        let mut keys = |rows: &Rows, start: f32| {
            for (row, keys) in rows.iter().enumerate().skip(first) {
                let mut at = start;
                for key in keys {
                    let cell = rect(left + at * unit, top + (row - first) as f32 * unit, key.width * unit, key.rows * unit);
                    let color = self.color_at((at + key.width / 2.0) / across, (row as f32 + 0.5) / 6.0);
                    self.key(key, cell, unit, color);
                    at += key.width;
                }
            }
        };
        keys(&layout.main, 0.0);
        if has_arrows {
            keys(&layout.arrows, 15.25);
        }
        if has_numbers {
            keys(&layout.numbers, 18.5);
        }
    }

    // Light shines out around a dark cap. Pressing a key pushes the cap down and floods it with light.
    fn key(&mut self, key: &KeySpot, cell: Rect, unit: f32, color: Rgb) {
        let Some(place) = key.place else { return };
        let level = self.input.level_of(place) as f32;
        let round = unit * 0.13;
        let is_dark = color.is_dark();
        let bright: Color = if is_dark { PRESSED } else { color }.into();

        if level > 0.0 {
            self.c.fill(cell.grow(unit * 0.1 * level), round * 1.8, bright.alpha((130.0 * level) as u8));
        }
        self.c.fill(cell.grow(-unit * 0.05), round, Color::from(if is_dark { DARK } else { color }));

        let cap = rect(cell.x + unit * 0.1, cell.y + unit * (0.08 + 0.07 * level), cell.w - unit * 0.2, cell.h - unit * 0.26);
        self.c.fill(cap, round, down(cap, &CAP));
        if level > 0.0 {
            self.c.fill(cap, round, bright.alpha((225.0 * level) as u8));
        }

        if key.label.is_empty() {
            return;
        }
        let ink: Color = if level > 0.5 {
            Color::hex(0x141116)
        } else if is_dark {
            Color::hex(0x8A838B)
        } else {
            mix(color, Rgb::WHITE, 0.45).into()
        };
        let size = unit * if key.label.chars().count() == 1 { 0.4 } else { 0.28 };
        self.c.text_middle(&key.label, cap.shift(0.0, -size * 0.05), font(Face::Keys, size), ink);
    }

    // ---- Mouse ----

    fn mouse(&mut self, w: f32, h: f32) {
        let height = h * 0.78;
        let width = height * 0.6;
        let (left, top, middle) = ((w - width) / 2.0, (h - height) / 2.0, w / 2.0);
        let slide = (self.input.slide.0 as f32, self.input.slide.1 as f32);
        self.c.push_shift(slide.0, slide.1 * 0.6);
        self.c.push_turn(slide.0 * 0.7, (middle, h * 0.7));

        // The lit strips are the same shape, a bit wider, peeking out from behind the body.
        let area = rect(left, top, width, height);
        let edge = mouse_shape(&self.c.tools, rect(left - 3.5, top + height * 0.1, width + 7.0, height * 0.87));
        let shape = mouse_shape(&self.c.tools, area);
        if let (Ok(edge), Ok(shape)) = (edge, shape) {
            let under: Color = self.color_at(0.5, 0.8).into();
            let glow = [(0.55, under.alpha(120)), (1.0, under.alpha(0))];
            let center = (middle, top + height * 0.54);
            self.c.oval(center, width * 0.86, height * 0.66, Paint::Round(center, width * 0.86, height * 0.66, &glow));
            self.c.fill_shape(&edge, self.light(0.5, 0.8));
            self.c.fill_shape(&shape, down(area, &BODY));
            let palm = (left + width * 0.36, top + height * 0.66); // where a lamp above it would shine
            self.c.fill_shape(&shape, Paint::Round(palm, width * 0.5, height * 0.3, &[(0.0, Color::argb(0x22FFFFFF)), (1.0, Color::argb(0x00FFFFFF))]));

            self.c.push_layer(Some(&shape), 1.0);
            let split = top + height * 0.42;
            self.press(Button::Left, rect(left, top, width / 2.0, split - top));
            self.press(Button::Right, rect(middle, top, width / 2.0, split - top));
            self.press(Button::Forward, rect(left, top + height * 0.45, width * 0.1, height * 0.11));
            self.press(Button::Back, rect(left, top + height * 0.58, width * 0.1, height * 0.11));
            self.c.line((middle, top), (middle, split), SEAM, 1.4);
            self.c.line((left, split), (left + width, split), SEAM, 1.4);
            for i in 0..2 {
                let side = rect(left - 4.0, top + height * (0.45 + i as f32 * 0.13), width * 0.1 + 4.0, height * 0.11);
                self.c.outline(side, 3.0, SEAM, 1.4);
            }
            self.c.pop_layer();
            self.c.stroke_shape(&shape, OUTLINE, 1.0, Stroke::Plain);
        }

        // The wheel, with ridges that roll when you scroll.
        let press = self.input.level_of(button_place(Button::Middle)) as f32;
        let wheel = rect(middle - width * 0.07, top + height * 0.12, width * 0.14, height * 0.2);
        let socket = wheel.grow(2.5);
        self.c.fill(socket, socket.w / 2.0, HOLE);
        self.c.fill(wheel, wheel.w / 2.0, self.light(0.5, 0.2));
        let step = wheel.h / 6.0;
        let roll = (self.input.wheel as f32 * step * 1.5) % step;
        for i in -1..=7 {
            // Shorter near the round ends, so they stay inside the wheel.
            let y = wheel.y + i as f32 * step + roll;
            let round = wheel.w / 2.0;
            let past = (wheel.y + round - y).max(y - (wheel.bottom() - round)).max(0.0);
            if past < round {
                let half = (round * round - past * past).sqrt();
                self.c.line((middle - half, y), (middle + half, y), SEAM, 1.4);
            }
        }
        if press > 0.0 {
            self.c.fill(wheel, wheel.w / 2.0, Color::WHITE.alpha((190.0 * press) as u8));
        }
        self.c.pop_move();
        self.c.pop_move();
    }

    fn press(&self, button: Button, area: Rect) {
        let level = self.input.level_of(button_place(button)) as f32;
        if level > 0.0 {
            let color = self.color_at(0.5, 0.3);
            let color: Color = if color.is_dark() { PRESSED } else { color }.into();
            let light = [(0.0, color.alpha((230.0 * level) as u8)), (1.0, color.alpha((90.0 * level) as u8))];
            self.c.fill_rect(area, down(area, &light));
        }
    }

    // ---- Fans ----

    fn fans(&mut self, w: f32, h: f32) {
        // One fan for each header that's set up.
        let set_up = self.device.zones.iter().filter(|zone| zone.light_count > 0).count();
        let fans = set_up.clamp(if self.device.light_count() > 0 { 1 } else { 2 }, 3) as f32;
        let radius = (h * 0.35).min(w * 0.84 / (fans * 2.24));
        for i in 0..fans as i32 {
            let center = (w / 2.0 + (i as f32 - (fans - 1.0) / 2.0) * radius * 2.24, h / 2.0);
            let side = radius * 1.06;
            self.body(rect(center.0 - side, center.1 - side, side * 2.0, side * 2.0), radius * 0.26);
            for (x, y) in [(-0.86, -0.86), (0.86, -0.86), (-0.86, 0.86), (0.86, 0.86)] {
                self.c.oval((center.0 + side * x, center.1 + side * y), radius * 0.055, radius * 0.055, HOLE);
            }
            self.fan(center, radius * 0.94, 0.0, 1.0);
        }
    }

    // "from" and "span" say which part of the strip the ring of lights shows.
    fn fan(&mut self, center: (f32, f32), radius: f32, from: f32, span: f32) {
        // One curved blade pointing up, for a fan that is 1 wide from the middle to the edge.
        const BLADE: &str = "M-.1,-.2 C-.16,-.45 -.1,-.7 .06,-.88 C.2,-.88 .34,-.84 .45,-.76 C.28,-.6 .2,-.42 .16,-.18 Z";
        self.c.oval(center, radius, radius, HOLE);

        // The blades are frosted, so they pick up the light around them, most of all at the tips.
        let tint = self.color_at(from + span * 0.5, 0.5);
        let lit = |amount: f64| Color::from(if tint.is_dark() { DARK } else { mix(DARK, tint, amount) });
        let blade = [(0.25, lit(0.1)), (0.7, lit(0.3)), (1.0, lit(0.75))];
        if let Ok(shape) = self.c.tools.kept_shape(BLADE) {
            self.c.push_shift(center.0, center.1);
            self.c.push_scale(radius, radius, (0.0, 0.0));
            for i in 0..9 {
                self.c.push_turn(self.movement.fan_angle as f32 + i as f32 * 40.0, (0.0, 0.0));
                self.c.fill_shape(&shape, Paint::Round((0.0, 0.0), 1.0, 1.0, &blade));
                self.c.pop_move();
            }
            self.c.pop_move();
            self.c.pop_move();
        }
        let hub = rect(center.0 - radius * 0.27, center.1 - radius * 0.27, radius * 0.54, radius * 0.54);
        self.c.oval(center, radius * 0.27, radius * 0.27, down(hub, &BODY));
        self.c.ring(center, radius * 0.27, radius * 0.27, OUTLINE, 1.0);

        const PIECES: i32 = 30;
        let thick = (radius * 0.1).max(2.5);
        let on_edge = |turn: f32| (center.0 + radius * (turn * TAU).sin(), center.1 - radius * (turn * TAU).cos());
        for i in 0..PIECES {
            let (start, end) = (i as f32 / PIECES as f32, (i as f32 + 1.1) / PIECES as f32);
            let color = self.light(from + span * (i as f32 + 0.5) / PIECES as f32, 0.5);
            if color != DARK.into() {
                for (wide, strength) in [(5.0, 26), (3.4, 40), (2.0, 70)] {
                    self.c.line(on_edge(start), on_edge(end), color.alpha(strength), thick * wide);
                }
            }
            self.c.line(on_edge(start), on_edge(end), color, thick);
        }
    }

    // ---- Everything else ----

    fn memory(&mut self, w: f32, h: f32) {
        let width = w * 0.78;
        let height = (h * 0.44).min(width * 0.3);
        let (left, top) = ((w - width) / 2.0, (h - height) / 2.0);
        for i in (0..30).filter(|i| *i != 16) {
            // The gap is the notch that stops you putting it in backwards.
            self.c.fill_rect(rect(left + width * (0.04 + i as f32 * 0.0308), top + height - 2.0, width * 0.02, height * 0.13), GOLD);
        }

        // The metal cover, with cut corners and a few angled lines.
        let cover = self.c.tools.path(|pen| {
            pen.move_to(left, top + height * 0.16);
            for (x, y) in [(1.0, 0.16), (1.0, 0.78), (0.97, 1.0), (0.03, 1.0), (0.0, 0.78)] {
                pen.line_to(left + width * x, top + height * y);
            }
            pen.close();
        });
        if let Ok(cover) = cover {
            self.c.fill_shape(&cover, down(rect(left, top + height * 0.16, width, height * 0.84), &BODY));
            self.c.stroke_shape(&cover, OUTLINE, 1.0, Stroke::Plain);
        }
        for i in 0..3 {
            let x = left + width * (0.66 + i as f32 * 0.07);
            self.c.line((x + width * 0.05, top + height * 0.34), (x, top + height * 0.84), SHINE, 1.0);
        }
        self.c.fill(rect(left + width * 0.06, top + height * 0.46, width * 0.3, height * 0.2), 2.0, HOLE);
        let pieces = self.device.light_count().clamp(4, 16);
        let bar = rect(left + 3.0, top - height * 0.12, width - 6.0, height * 0.32);
        self.spill(bar, bar.h * 0.45, height * 0.3);
        self.bar(bar, pieces, None);
    }

    fn graphics_card(&mut self, w: f32, h: f32) {
        let width = w * 0.8;
        let height = (h * 0.58).min(width * 0.4);
        let (left, top) = ((w - width) / 2.0, (h - height) / 2.0);
        self.c.fill_rect(rect(left + width * 0.16, top + height - 2.0, width * 0.42, height * 0.08), GOLD);
        self.body(rect(left, top, width, height), 7.0);
        for i in 0..2 {
            let i = i as f32;
            self.fan((left + width * (0.27 + i * 0.46), top + height * 0.57), height * 0.34, i * 0.5, 0.5);
        }
        let bar = rect(left + width * 0.06, top + height * 0.05, width * 0.88, height * 0.09);
        self.spill(bar, bar.h * 0.45, height * 0.1);
        self.bar(bar, 16, None);
    }

    fn motherboard(&mut self, w: f32, h: f32) {
        let height = h * 0.8;
        let width = height * 0.92;
        let (left, top) = ((w - width) / 2.0, (h - height) / 2.0);
        let part = |x: f32, y: f32, across: f32, tall: f32| rect(left + width * x, top + height * y, width * across, height * tall);
        self.body(rect(left, top, width, height), 5.0);
        let hole = |area: Rect, round: f32| {
            self.c.fill(area, round, HOLE);
            self.c.outline(area, round, OUTLINE, 1.0);
        };
        hole(part(0.3, 0.16, 0.26, 0.26), 3.0); // processor
        for i in 0..4 {
            hole(part(0.66 + i as f32 * 0.06, 0.1, 0.03, 0.42), 0.0); // memory slots
        }
        for i in 0..2 {
            hole(part(0.12, 0.6 + i as f32 * 0.16, 0.5, 0.05), 1.0); // card slots
        }
        self.c.fill(part(0.7, 0.64, 0.2, 0.22), 4.0, self.light(0.5, 0.5));
        self.bar(part(0.05, 0.06, 0.16, 0.46), 6, None);
    }

    fn headset(&mut self, w: f32, h: f32) {
        let size = (h * 0.31).min(w * 0.24);
        let (middle, y) = (w / 2.0, h * 0.56);
        let band = self.c.tools.path(|pen| {
            pen.move_to(middle - size, y);
            pen.half_oval_to(middle + size, y, size, size * 1.05);
        });
        if let Ok(band) = band {
            self.c.stroke_shape(&band, DARK.into(), size * 0.17, Stroke::Plain);
            self.c.stroke_shape(&band, SHINE, 1.0, Stroke::Plain);
        }
        for side in [-1.0, 1.0] {
            let center = (middle + side * size, y + size * 0.3);
            self.body(rect(center.0 - size * 0.32, center.1 - size * 0.52, size * 0.64, size * 1.04), size * 0.28);
            self.c.ring(center, size * 0.17, size * 0.31, self.light(if side < 0.0 { 0.25 } else { 0.75 }, 0.5), size * 0.07);
        }
    }

    fn mouse_mat(&mut self, w: f32, h: f32) {
        let (width, height) = (w * 0.76, h * 0.62);
        let mat = rect((w - width) / 2.0, (h - height) / 2.0, width, height);
        self.spill(mat, 12.0, h * 0.1);
        self.bar(mat.grow(3.0), 20, Some(12.0));
        self.c.fill(mat, 9.0, down(mat, &BODY));
    }

    fn strip(&mut self, w: f32, h: f32) {
        if self.device.light_count() == 1 {
            // The whole strip is one color.
            let bar = rect(w * 0.09, h / 2.0 - 8.0, w * 0.82, 16.0);
            self.spill(bar.grow(5.0), 10.0, h * 0.14);
            self.body(bar.grow(5.0), 10.0);
            return self.bar(bar, 1, None);
        }
        let lights = self.device.light_count().clamp(1, 30);
        let (left, width, middle) = (w * 0.09, w * 0.82, h / 2.0);
        let step = width / lights as f32;
        let size = (step * 0.62).min(15.0);
        let body = rect(left - 5.0, middle - size * 0.95 - 3.0, width + 10.0, size * 1.9 + 6.0);
        self.spill(body, 6.0, h * 0.12);
        self.body(body, 6.0);
        for i in 0..lights {
            let along = (i as f32 + 0.5) / lights as f32;
            let center = (left + width * along, middle);
            let color = self.light(along, 0.5);
            if color != DARK.into() {
                let glow = [(0.0, color.alpha(150)), (1.0, color.alpha(0))];
                self.c.oval(center, size * 1.7, size * 1.7, Paint::Round(center, size * 1.7, size * 1.7, &glow));
            }
            self.c.fill(rect(center.0 - size / 2.0, middle - size / 2.0, size, size), size * 0.25, color);
        }
    }
}

impl Picture<'_> {
    fn bulb(&mut self, w: f32, h: f32) {
        let size = (h * 0.21).min(w * 0.2);
        let middle = (w / 2.0, h * 0.44);
        let color = self.light(0.5, 0.5);
        if color != DARK.into() {
            let glow = [(0.0, color.alpha(170)), (1.0, color.alpha(0))];
            self.c.oval(middle, size * 2.0, size * 2.0, Paint::Round(middle, size * 2.0, size * 2.0, &glow));
        }
        // The neck and the screw go first, so the glass covers where they meet.
        let neck = rect(middle.0 - size * 0.45, middle.1 + size * 0.6, size * 0.9, size * 0.85);
        self.c.fill(neck, size * 0.12, color);
        let screw = rect(middle.0 - size * 0.42, neck.bottom() - 2.0, size * 0.84, size * 0.62);
        self.body(screw, size * 0.14);
        for i in 1..4 {
            let y = screw.y + screw.h * i as f32 / 4.0;
            self.c.line((screw.x + 2.0, y), (screw.right() - 2.0, y - 2.0), SEAM, 1.4);
        }
        self.c.oval(middle, size, size, color);
        let shine = (middle.0 - size * 0.32, middle.1 - size * 0.36);
        let soft = [(0.0, Color::argb(0x80FFFFFF)), (1.0, Color::argb(0x00FFFFFF))];
        self.c.oval(shine, size * 0.5, size * 0.42, Paint::Round(shine, size * 0.5, size * 0.42, &soft));
    }
}

// Rounded at the front, a little narrower at the grip, wider at the palm.
fn mouse_shape(tools: &Tools, r: Rect) -> windows::core::Result<windows::Win32::Graphics::Direct2D::ID2D1Geometry> {
    let at = |x: f32, y: f32| (r.x + r.w * x, r.y + r.h * y);
    tools.path(|pen| {
        pen.move_to(at(0.5, 0.0).0, at(0.5, 0.0).1);
        pen.curve_to(at(0.82, 0.0), at(0.95, 0.05), at(0.96, 0.22));
        pen.curve_to(at(0.97, 0.36), at(0.92, 0.44), at(0.94, 0.6));
        pen.curve_to(at(0.99, 0.87), at(0.8, 1.0), at(0.5, 1.0));
        pen.curve_to(at(0.2, 1.0), at(0.01, 0.87), at(0.06, 0.6));
        pen.curve_to(at(0.08, 0.44), at(0.03, 0.36), at(0.04, 0.22));
        pen.curve_to(at(0.05, 0.05), at(0.18, 0.0), at(0.5, 0.0));
        pen.close();
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pops_out_and_settles_back_completely() {
        let mut movement = Movement::default();
        for _ in 0..60 {
            movement.advance(1.0 / 60.0, 1.0, (0.5, -0.5), true);
        }
        assert_eq!(movement.pop, 1.0);
        assert!(movement.fan_speed > 0.8);
        for _ in 0..120 {
            movement.advance(1.0 / 60.0, 0.0, (0.0, 0.0), false);
        }
        assert!(!movement.is_popped());
    }
}
