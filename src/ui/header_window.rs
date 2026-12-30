//! Where you say how many lights are plugged into each fan header.

use std::sync::Arc;

use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;

use super::canvas::*;
use super::glass;
use super::widgets::*;
use crate::app::{Action, Shared};
use crate::lighting::device::Device;

const WIDTH: f32 = 460.0;
const LEFT: f32 = 24.0;
const ROW: f32 = 34.0;
const USUAL_MOST: i32 = 120;
const WORDS: &str = "Fans and light strips plug into headers on your motherboard, which can't tell how many lights are connected. If you don't know either, use 60. Too many is fine, but with too few some lights stay dark.";
const WORDS_TALL: f32 = 19.0 * 4.0;

pub struct HeaderWindow {
    device: Arc<Device>,
    headers: Vec<Header>,
}

struct Header {
    zone: i32,
    name: String,
    min: f64,
    max: f64,
    count: f64,
    applied: i32,
}

impl HeaderWindow {
    pub fn new(device: Arc<Device>) -> HeaderWindow {
        let headers = device.zones.iter().filter(|zone| zone.can_resize()).map(|zone| Header {
            zone: zone.index,
            name: zone.name.replace("Addressable RGB ", ""), // "Addressable RGB Header 1" is a mouthful
            min: zone.min as f64,
            max: zone.light_count.max(zone.max.min(USUAL_MOST)) as f64,
            count: zone.light_count as f64,
            applied: zone.light_count,
        });
        HeaderWindow { headers: headers.collect(), device }
    }

    pub fn size(&self) -> (f32, f32) {
        (WIDTH, 52.0 + WORDS_TALL + 16.0 + ROW * self.headers.len() as f32 + 12.0 + 32.0 + 22.0)
    }

    pub fn frame(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let whole = ui.whole();
        ui.c.fill_rect(whole, glass::tint(&shared.settings));
        ui.c.text_left("Set up fans and strips", rect(LEFT, 18.0, 300.0, 24.0), TITLE, TEXT);
        let right = whole.w - LEFT;
        ui.c.text_in(WORDS, LEFT, 52.0, NORMAL, TEXT_SOFT, right - LEFT, 19.0, Fit::Wrap);

        let mut y = 52.0 + WORDS_TALL + 16.0;
        for header in &mut self.headers {
            ui.c.text_left(&header.name, rect(LEFT, y, 116.0, ROW), NORMAL, TEXT_SOFT);
            let about = Range { min: header.min, max: header.max, small: 1.0, large: 10.0 };
            let area = rect(LEFT + 120.0, y + 5.0, right - LEFT - 120.0 - 62.0, 24.0);
            let slide = ui.slider(id("header") + header.zone as u32 * 2, area, about, header.count, true);
            header.count = slide.value;
            let text = if header.count < 0.5 { "Empty".into() } else { format!("{:.0} lights", header.count) };
            ui.c.text_right(&text, rect(LEFT, y, right - LEFT, ROW), NORMAL, TEXT);
            if slide.settled {
                header.apply(&self.device, shared);
            }
            y += ROW;
        }

        y += 12.0;
        let (sixty, done) = (ui.button_width("Use 60 for all"), ui.button_width("Done"));
        if ui.button(id("sixty"), rect(LEFT, y, sixty, 32.0), "Use 60 for all", true) {
            for header in &mut self.headers {
                header.count = 60f64.clamp(header.min, header.max);
                header.apply(&self.device, shared);
            }
        }
        if ui.button(id("done"), rect(right - done, y, done, 32.0), "Done", true) || ui.take_key(VK_ESCAPE) {
            shared.actions.push(Action::CloseDialog);
        }
    }
}

impl Header {
    fn apply(&mut self, device: &Arc<Device>, shared: &Shared) {
        let count = self.count.round() as i32;
        if self.applied != count {
            self.applied = count;
            shared.engine.set_light_count(device, self.zone, count);
        }
    }
}
