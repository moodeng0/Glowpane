//! The small card near the clock that says there's a new version, and asks if you want it.

use std::time::{Duration, Instant};

use super::canvas::*;
use super::glass;
use super::widgets::*;
use crate::app::{Action, Shared};
use crate::settings::Updates;
use crate::system;

pub const SIZE: (f32, f32) = (392.0, 184.0);

pub enum Step {
    Asking,
    /// How far along the download is, from 0 to 1.
    Working(f64),
    Failed(String),
    /// The new version is running now.
    Finished,
}

pub struct UpdateCard {
    version: String,
    pub step: Step,
    /// Whether to do this by itself from now on.
    is_always: bool,
    /// It goes away by itself after a while, but not while the mouse is on it.
    leaves: Instant,
    logo: Vec<u32>,
}

impl UpdateCard {
    pub fn new(version: String, step: Step) -> UpdateCard {
        UpdateCard { version, step, is_always: false, leaves: Instant::now(), logo: vec![] }.stay()
    }

    fn stay(mut self) -> UpdateCard {
        self.leaves = Instant::now() + self.patience();
        self
    }

    fn patience(&self) -> Duration {
        Duration::from_secs(if matches!(self.step, Step::Finished) { 10 } else { 60 })
    }

    pub fn show(&mut self, step: Step) {
        self.step = step;
        self.leaves = Instant::now() + self.patience();
    }

    pub fn frame(&mut self, ui: &mut Ui, shared: &mut Shared) {
        const LEFT: f32 = 20.0;
        const LOGO: u32 = 96;
        let whole = ui.whole();
        let right = whole.w - LEFT;
        ui.c.fill_rect(whole, glass::tint(&shared.settings));

        if self.logo.is_empty() {
            self.logo = crate::app::logo_spots(LOGO);
        }
        if let Some(logo) = ui.c.moving_picture(id("logo"), LOGO, LOGO, Some(&self.logo)) {
            let area = rect(LEFT - 2.0, 16.0, 28.0, 28.0);
            ui.c.fill_rect(area, Paint::Picture(&logo, area, 1.0));
        }
        let version = &self.version;
        let (title, words) = match &self.step {
            Step::Asking => (
                format!("Glowpane {version} is out"),
                format!("You have {}. Updating takes a few seconds, and your lights and settings stay the same.", system::VERSION),
            ),
            Step::Working(_) => (format!("Getting Glowpane {version}"), "It opens again by itself when it's done.".into()),
            Step::Failed(why) => ("The update didn't work".into(), why.clone()),
            Step::Finished => (format!("Glowpane is now {version}"), "Your lights and settings are the same as before.".into()),
        };
        ui.c.text_left(&title, rect(LEFT + 36.0, 16.0, right - LEFT - 60.0, 28.0), HEADING, TEXT);
        ui.c.text_in(&words, LEFT, 56.0, NORMAL, TEXT_SOFT, right - LEFT, 19.0, Fit::Wrap);

        // Closing it means "not now". While it's working there's nothing to say no to anymore.
        let is_working = matches!(self.step, Step::Working(_));
        let mut wants_close = false;
        if !is_working {
            wants_close = ui.window_button(id("close"), rect(whole.w - 40.0, 0.0, 40.0, 32.0), Some("\u{E8BB}")).clicked;
        }

        let row = rect(LEFT, whole.h - 20.0 - 32.0, right - LEFT, 32.0);
        let mut x = row.right();
        let mut button = |ui: &mut Ui, text: &str, is_main: bool| {
            let width = ui.button_width(text);
            x -= width;
            let clicked = if is_main { ui.main_button(id(text), rect(x, row.y, width, 32.0), text) } else { ui.button(id(text), rect(x, row.y, width, 32.0), text, true) };
            x -= 8.0;
            clicked
        };
        match &self.step {
            Step::Asking => {
                self.is_always ^= ui.check_box(id("always"), LEFT, 104.0, "Update by itself from now on", self.is_always, true).clicked;
                if button(ui, "Update", true) {
                    if self.is_always {
                        shared.settings.updates = Updates::Automatic;
                        shared.settings.save();
                    }
                    shared.actions.push(Action::Update);
                }
                wants_close |= button(ui, "Later", false);
            }
            Step::Working(done) => {
                let line = rect(LEFT, row.y + 14.0, row.w, 3.0);
                ui.c.fill(line, 1.5, Color::argb(0x33FFFFFF));
                ui.c.fill(rect(line.x, line.y, line.w * *done as f32, 3.0), 1.5, Color::hex(0xF0ECEF));
            }
            Step::Failed(_) => {
                if button(ui, "Try again", true) {
                    shared.actions.push(Action::Update);
                }
            }
            Step::Finished => wants_close |= button(ui, "OK", true),
        }
        if !is_working {
            let text = if matches!(self.step, Step::Failed(_)) { "Get it yourself" } else { "What's new" };
            let width = ui.button_width(text);
            if ui.button(id("page"), rect(LEFT, row.y, width, 32.0), text, true) {
                shared.actions.push(Action::ShowWhatsNew(version.clone()));
            }
        }

        if wants_close {
            if !matches!(self.step, Step::Finished) {
                shared.settings.said_later_to = version.clone();
                shared.settings.save();
            }
            shared.actions.push(Action::CloseUpdateCard);
        } else if ui.mouse().is_some() || is_working {
            self.leaves = Instant::now() + self.patience();
        } else if Instant::now() >= self.leaves {
            shared.actions.push(Action::CloseUpdateCard);
        }
        ui.m.wake_at(self.leaves);
    }
}
