//! The small moving picture on an effect or scene button. It works out a few hundred soft spots of light and lets
//! the graphics card blend them together.

use super::canvas::{Canvas, Color, Paint, Rect};
use super::scene_art;
use super::widgets::Id;
use crate::lighting::effects::{Effect, Look, Rgb, dim, mix};

const ACROSS: usize = 36;
const DOWN: usize = 20;

pub struct LookPicture {
    time: f64,
    waited: f64,
}

impl Default for LookPicture {
    fn default() -> LookPicture {
        LookPicture { time: 3.0, waited: 1.0 }
    }
}

impl LookPicture {
    /// Moves the light along and draws it. `art` is the name of a drawing from scene_art.rs to put in front.
    pub fn draw(&mut self, c: &mut Canvas, number: Id, area: Rect, look: &Look, art: Option<&str>, seconds: f64) {
        // 30 times a second is smooth enough for something this small.
        self.waited += seconds;
        let mut picture = None;
        if self.waited >= 0.03 {
            self.time += self.waited.min(0.1) * look.rate();
            self.waited = 0.0;
            picture = c.moving_picture(number, ACROSS as u32, DOWN as u32, Some(&spots(look, self.time)));
        }
        let picture = picture.or_else(|| c.moving_picture(number, ACROSS as u32, DOWN as u32, None));
        let picture = picture.or_else(|| c.moving_picture(number, ACROSS as u32, DOWN as u32, Some(&spots(look, self.time))));

        if let Some(picture) = picture {
            c.fill(area, 6.0, Paint::Picture(&picture, area, 1.0));
        }
        if let Some(art) = art
            && let Some(sheet) = c.still_picture(number ^ 0x4000_0000, area.w, area.h, |c| scene_art::draw(c, art, area.w, area.h))
        {
            c.fill(area, 6.0, Paint::Picture(&sheet, area, 1.0));
        }
        // Darker at the bottom, so the name can be read on any color.
        let shade = [(0.3, Color::CLEAR), (1.0, Color::argb(0xC4000000))];
        c.fill(area, 6.0, Paint::Line((0.0, area.y), (0.0, area.bottom()), &shade));
    }
}

fn spots(look: &Look, time: f64) -> Vec<u32> {
    let plain = Look { effect: Effect::Solid, ..look.clone() }; // the same look, but just its colors
    let mut spots = Vec::with_capacity(ACROSS * DOWN);
    for row in 0..DOWN {
        for column in 0..ACROSS {
            let c = spot(look, &plain, (column as f64 + 0.5) / ACROSS as f64, (row as f64 + 0.5) / DOWN as f64, time);
            spots.push(0xFF00_0000 | (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32);
        }
    }
    spots
}

fn spot(look: &Look, plain: &Look, x: f64, y: f64, time: f64) -> Rgb {
    match look.effect {
        Effect::Twinkle => {
            // A few round sparkles, a little out of line, instead of hundreds of tiny ones.
            const STARS_ACROSS: f64 = 5.0;
            const STARS_DOWN: f64 = 3.0;
            let (column, row) = ((x * STARS_ACROSS).floor(), (y * STARS_DOWN).floor());
            let (shift_x, shift_y) = ((column * 5.1 + row * 9.7).sin() * 0.16, (column * 7.3 + row * 3.1).sin() * 0.16);
            let (star_x, star_y) = ((column + 0.5 + shift_x) / STARS_ACROSS, (row + 0.5 + shift_y) / STARS_DOWN);
            let far = ((x - star_x) * STARS_ACROSS * 2.0).powi(2) + ((y - star_y) * STARS_DOWN * 2.0).powi(2);
            let star = dim(look.at(star_x, star_y, time), (-far * 3.2).exp());
            let sky = dim(plain.at(x, y, 0.0), 0.24);
            Rgb { r: star.r.max(sky.r), g: star.g.max(sky.g), b: star.b.max(sky.b) }
        }
        Effect::Comet => {
            // A bright head with a tail that gets thinner behind it.
            const LENGTH: f64 = 0.9;
            let behind = time * 0.45 % 1.6 - x;
            let left = (1.0 - behind / LENGTH).clamp(0.0, 1.0); // 1 at the head, 0 at the end of the tail
            let along = if behind < 0.0 { (-(behind / 0.045).powi(2)).exp() } else { left.powf(1.6) };
            let glow = along * (-((y - 0.38) / (0.05 + 0.11 * left)).powi(2)).exp();
            let color = dim(plain.at(x, y, 0.0), 0.07 + 0.93 * glow);
            mix(color, Rgb::WHITE, 0.55 * glow.powi(5))
        }
        Effect::Fire | Effect::Rainbow | Effect::Aurora => look.at(x, y, time),
        _ => {
            // Plain colors get a soft glow, so they look like light and not like paint.
            let edge = (x - 0.5).powi(2) + (y - 0.4).powi(2);
            dim(look.at(x, y, time), 1.0 - edge * 0.9)
        }
    }
}
