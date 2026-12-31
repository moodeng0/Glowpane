//! The installer window. It installs, updates and removes Glowpane.

use std::borrow::Cow;
use std::f32::consts::PI;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;

use super::canvas::*;
use super::glass;
use super::widgets::*;
use super::window::Cursor;
use crate::app::{Action, Courier, Letter};
use crate::settings::{self, Settings, wants_animation};
use crate::setup::{Problem, Work, engine_setup, installer, other_apps};
use crate::system;

pub const SIZE: (f32, f32) = (800.0, 480.0);
pub const TITLE_BAR: f32 = 40.0;

const SOFT: Color = Color::hex(0xC4BCC3);
const WHAT_YOU_GET: &str = "8 Lighting Effects\nKeyboards & Mice\nFans & Light Strips\nHeadsets & Mouse Pads";

#[derive(PartialEq)]
enum Step {
    Ready,
    Working,
    Finished,
}

pub struct SetupWindow {
    is_removing: bool,
    step: Step,
    settings: Settings, // only for how the glass looks
    courier: Courier,
    cancel: Arc<AtomicBool>,

    wants_everything: bool,
    start_with_windows: bool,
    on_desktop: bool,
    delete_settings: bool,

    problem: Option<String>,
    progress: (String, f64),
    is_too_late_to_cancel: bool,
    /// Asked once per step, because looking for files for every frame would be slow.
    needs_engine: bool,
    is_installed: bool,
    /// Other lighting apps that are open, and whether to close them
    others: Vec<&'static str>,
    closes_others: bool,
    /// The ones that were open when the work started
    closed: Vec<&'static str>,

    logo: Vec<u32>,
    drifts: bool,
    time: f64,
}

impl SetupWindow {
    pub fn new(is_removing: bool, courier: Courier) -> SetupWindow {
        let is_installed = installer::is_installed();
        SetupWindow {
            is_removing,
            step: Step::Ready,
            settings: Settings::default(),
            courier,
            cancel: Arc::default(),
            wants_everything: true,
            start_with_windows: is_installed && settings::starts_with_windows(),
            on_desktop: installer::has_desktop_shortcut(),
            delete_settings: false,
            problem: None,
            progress: Default::default(),
            is_too_late_to_cancel: false,
            needs_engine: engine_setup::is_needed(),
            is_installed,
            others: other_apps::open(),
            closes_others: true,
            closed: vec![],
            logo: vec![],
            drifts: wants_animation(),
            time: 0.0,
        }
    }

    pub fn title(&self) -> &'static str {
        if self.is_removing { "Remove Glowpane" } else { "Glowpane Setup" }
    }

    /// Asks to close. False means the work has to stop first, so nothing is left half done. Asking again always
    /// works, in case it's stuck.
    pub fn may_close(&self) -> bool {
        self.step != Step::Working || self.cancel.swap(true, Relaxed)
    }

    // ---- Doing the work ----

    fn start(&mut self) {
        self.step = Step::Working;
        self.problem = None;
        self.is_too_late_to_cancel = false;
        self.progress = (if self.is_removing { "Removing Glowpane…" } else { "Getting ready…" }.into(), 0.0);
        self.cancel = Arc::default();

        let courier = self.courier.clone();
        let report = courier.clone();
        let work = Work { report: Arc::new(move |text, done| report.send(Letter::Progress(text.into(), done))), cancel: self.cancel.clone() };
        self.closed = if self.closes_others && !self.is_removing { std::mem::take(&mut self.others) } else { vec![] };
        let closing = (!self.closed.is_empty()).then(|| format!("Closing {}…", other_apps::in_words(&self.closed)));
        let (is_removing, delete_settings) = (self.is_removing, self.delete_settings);
        let (starts, on_desktop, wants_engine) = (self.start_with_windows, self.on_desktop, self.needs_engine && self.wants_everything);
        std::thread::spawn(move || {
            let result = if is_removing {
                installer::remove(delete_settings)
            } else {
                if let Some(text) = closing {
                    (work.report)(&text, 0.0);
                    other_apps::close();
                }
                // Copying the app is only a tiny part of the line. Getting OpenRGB is the rest.
                let share = if wants_engine { 0.05 } else { 1.0 };
                installer::install(starts, on_desktop, &work.part(0.0, share)).and_then(|_| {
                    if wants_engine { engine_setup::install(&work.part(share, 1.0 - share)) } else { Ok(()) }
                })
            };
            courier.send(Letter::Done(result));
        });
    }

    pub fn show_progress(&mut self, text: String, done: f64) {
        if self.step == Step::Working {
            // Windows is installing it now, so it's too late to cancel.
            self.is_too_late_to_cancel = text.starts_with("Setting up");
            self.progress = (text, done);
        }
    }

    pub fn finish(&mut self, result: Result<(), Problem>) {
        self.needs_engine = engine_setup::is_needed();
        self.is_installed = installer::is_installed();
        self.others = other_apps::open();
        self.closed.retain(|app| !self.others.contains(app));
        self.step = if result.is_ok() { Step::Finished } else { Step::Ready };
        self.problem = match result {
            Err(Problem::Failed(text)) => Some(text),
            _ => None,
        };
    }

    // ---- What the window shows at each step ----

    fn big_text(&self) -> &'static str {
        match (self.is_removing, &self.step) {
            (true, Step::Ready) => "Remove Glowpane?",
            (true, Step::Finished) => "Glowpane is gone",
            (true, Step::Working) => "",
            (false, Step::Finished) => "You're all set",
            (false, _) => WHAT_YOU_GET,
        }
    }

    fn note(&self) -> Cow<'_, str> {
        if let Some(problem) = &self.problem {
            return problem.into();
        }
        let is_done = self.step == Step::Finished && !self.is_removing;
        if is_done && !self.others.is_empty() {
            return format!("Still open: {}. Close it yourself, so your lights don't flash or show the wrong colors.", other_apps::in_words(&self.others)).into();
        }
        if is_done && !self.closed.is_empty() {
            return format!("Closed {}. It can open again with Windows, so switch that off in its own settings.", other_apps::in_words(&self.closed)).into();
        }
        let note = match (self.is_removing, &self.step) {
            (_, Step::Working) => &self.progress.0,
            (true, Step::Ready) if self.needs_engine => "",
            (true, Step::Ready) => "OpenRGB stays on your PC. If you don't need it, you can remove it in Windows Settings.",
            (true, Step::Finished) => "Your lights keep whatever they show now.",
            (false, Step::Finished) => "Close other lighting apps, such as SignalRGB or iCUE, so they don't fight over your lights.",
            (false, Step::Ready) if !self.needs_engine => "",
            (false, Step::Ready) if self.wants_everything => {
                "Also downloads OpenRGB, the free program that talks to your lights. Windows will ask for permission."
            }
            (false, Step::Ready) => {
                "Without OpenRGB, most devices won't show up. Wi-Fi lights, VIA keyboards, Hator Skyfall, AULA SC620 and most Roccat mice still will."
            },
        };
        note.into()
    }

    fn main_button(&self) -> &'static str {
        match (self.is_removing, &self.step) {
            (true, Step::Working) => "Removing…",
            (true, Step::Finished) => "Close",
            (false, Step::Working) => "Installing…",
            (false, Step::Finished) => "Open Glowpane",
            (_, Step::Ready) if self.problem.is_some() => "Try Again",
            (true, Step::Ready) => "Remove",
            (false, Step::Ready) if !self.is_installed => "Install",
            (false, Step::Ready) if installer::installed_version().as_deref() == Some(system::VERSION) => "Reinstall",
            (false, Step::Ready) => "Update",
        }
    }

    fn size_text(&self) -> String {
        if self.is_removing || self.step == Step::Finished {
            return String::new();
        }
        let engine = if self.needs_engine && self.wants_everything { engine_setup::download_size() } else { 0 };
        format!("{:.0} MB", ((installer::app_size() + engine) as f64 / 1e6).max(1.0))
    }

    pub fn frame(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        const LEFT: f32 = 24.0;
        let whole = ui.whole();
        let (w, h) = ui.size;
        self.time += ui.seconds;
        ui.c.fill_rect(whole, glass::tint(&self.settings));
        self.backdrop(ui);

        let place = |from_right: f32| rect(w - 46.0 * from_right, 0.0, 46.0, 36.0);
        if ui.window_button(id("minimize"), place(2.0), Some("\u{E921}")).clicked {
            actions.push(Action::Minimize);
        }
        if ui.window_button(id("close"), place(1.0), Some("\u{E8BB}")).clicked {
            actions.push(Action::Close);
        }

        // "Everything" and "Glowpane Only" at the top
        if !self.is_removing && self.needs_engine && self.step == Step::Ready {
            let mut x = LEFT;
            for (text, everything) in [("Everything", true), ("Glowpane Only", false)] {
                let is_chosen = self.wants_everything == everything;
                let width = ui.c.tools.measure(text, STRONG).0.ceil();
                let area = rect(x, 43.0, width, 26.0);
                let touch = ui.touch(id(text), area, true);
                ui.point_with(touch, Cursor::Hand);
                let color = if is_chosen || touch.hover { Color::WHITE } else { SOFT };
                ui.c.text_left(text, rect(x, 43.0, width + 4.0, 26.0), if is_chosen { STRONG } else { NORMAL }, color);
                if touch.clicked {
                    self.wants_everything = everything;
                    self.problem = None;
                }
                x += width + 16.0;
            }
        }
        ui.c.text_in(self.big_text(), LEFT, 77.0, font(Face::Bold, 21.0), TEXT, w - LEFT * 2.0, 34.0, Fit::Wrap);

        // Bottom row
        let row = rect(LEFT, h - 18.0 - 34.0, w - LEFT * 2.0, 34.0);
        ui.c.text_left("Glowpane", row, TITLE, TEXT);
        let after = LEFT + ui.c.tools.measure("Glowpane", TITLE).0 + 16.0;
        ui.c.text_left(&self.size_text(), rect(after, row.y + 2.0, 120.0, row.h), NORMAL, SOFT);

        let main = self.main_button();
        let main_width = (ui.c.tools.measure(main, STRONG).0.ceil() + 36.0).max(92.0);
        let mut x = row.right() - main_width;
        let can_go = self.step != Step::Working;
        // Pressing Enter installs, but pressing it by accident shouldn't remove anything.
        let by_enter = can_go && !self.is_removing && ui.m.focus == 0 && ui.take_key(VK_RETURN);
        let area = rect(x, row.y + 1.0, main_width, 32.0);
        let touch = ui.touch(id("main"), area, can_go);
        let fade = std::mem::replace(&mut ui.c.fade, if can_go { 1.0 } else { 0.45 });
        ui.c.fill(area, 6.0, Color::hex(if touch.held { 0xD6D0D5 } else if touch.hover { 0xFFFFFF } else { 0xF0ECEF }));
        ui.c.text_middle(main, area, STRONG, Color::hex(0x1A171B));
        ui.c.fade = fade;
        x -= 10.0;

        // Separate from the main button, so a double-click on Install can't cancel it
        if self.step == Step::Working && !self.is_removing {
            let width = ui.button_width("Cancel");
            x -= width;
            let can_cancel = !self.is_too_late_to_cancel && !self.cancel.load(Relaxed);
            if ui.button(id("cancel"), rect(x, row.y + 1.0, width, 32.0), "Cancel", can_cancel) {
                self.cancel.store(true, Relaxed);
            }
        } else if self.step == Step::Ready {
            x -= 10.0;
            let boxes: &mut [(&str, &mut bool)] = if self.is_removing {
                &mut [("Delete My Settings Too", &mut self.delete_settings)]
            } else {
                &mut [("Desktop Shortcut", &mut self.on_desktop), ("Start With Windows", &mut self.start_with_windows)]
            };
            for (text, on) in boxes {
                x -= ui.c.tools.measure(text, NORMAL).0.ceil() + 25.0;
                **on ^= ui.check_box(id(text), x, row.y + 8.0, text, **on, true).clicked;
                x -= 20.0;
            }
        }

        // Progress, just above the bottom row
        if self.step == Step::Working && !self.is_removing {
            let line = rect(LEFT, row.y - 17.0, row.w, 3.0);
            ui.c.fill(line, 1.5, Color::argb(0x33FFFFFF));
            ui.c.fill(rect(line.x, line.y, line.w * self.progress.1 as f32, 3.0), 1.5, Color::hex(0xF0ECEF));
        }
        const MOST: f32 = 660.0;
        let mut bottom = row.y - 29.0;
        if self.step == Step::Ready && !self.is_removing && !self.others.is_empty() {
            let text = format!("Close {} first, so your lights don't flash", other_apps::in_words(&self.others));
            self.closes_others ^= ui.check_box(id("close others"), LEFT, bottom - 18.0, &text, self.closes_others, true).clicked;
            bottom -= 30.0;
        }
        let note = self.note();
        let (_, tall) = ui.c.tools.measure_in(&note, NORMAL, MOST, 0.0, Fit::Wrap);
        ui.c.text_in(&note, LEFT, bottom - tall, NORMAL, Color::hex(0xD8D1D7), MOST, 0.0, Fit::Wrap);

        if touch.clicked || by_enter {
            match self.step {
                Step::Ready => self.start(),
                Step::Working => {}
                Step::Finished => {
                    if !self.is_removing {
                        installer::open_app();
                    }
                    actions.push(Action::Close);
                }
            }
        }
    }

    // The logo, huge and out of focus. It floats around slowly, unless Windows is set to show fewer animations.
    fn backdrop(&mut self, ui: &mut Ui) {
        let (w, h) = ui.size;
        let blobs = [((30.0, 20.0), 450.0, 350.0, 0xB0B01850), ((w - 30.0, h + 10.0), 450.0, 320.0, 0x8C7A3CC8)];
        for (middle, across, down, code) in blobs {
            let color = Color::argb(code);
            ui.c.oval(middle, across, down, Paint::Round(middle, across, down, &[(0.0, color), (1.0, color.alpha(0))]));
        }

        const SPOTS: u32 = 128;
        const EDGE: u32 = 32; // room for the blur
        const SHEET: u32 = SPOTS + EDGE * 2;
        if self.logo.is_empty() {
            self.logo = blur(&crate::app::logo_spots(SPOTS), SPOTS as usize, EDGE as usize);
        }
        if let Some(logo) = ui.c.moving_picture(id("big logo"), SHEET, SHEET, Some(&self.logo)) {
            let sway = |distance: f32, seconds: f32| if self.drifts { -distance * (self.time as f32 * PI / seconds).cos() } else { 0.0 };
            let size = 520.0 * SHEET as f32 / SPOTS as f32;
            let area = rect(485.0 - size / 2.0 + sway(22.0, 9.0), 230.0 - size / 2.0 + sway(12.0, 7.0), size, size);
            ui.c.fill_rect(area, Paint::Picture(&logo, area, 1.0));
        }

        // Darker behind the words, so they stay easy to read
        let shade = |strength: u8| Color::hex(0x130A10).alpha(strength);
        let sideways = [(0.0, shade(0xA0)), (0.38, shade(0x50)), (0.6, shade(0))];
        ui.c.fill_rect(ui.whole(), Paint::Line((0.0, 0.0), (w, 0.0), &sideways));
        let upwards = [(0.0, shade(0)), (0.75, shade(0xD0))];
        ui.c.fill_rect(rect(0.0, h - 190.0, w, 190.0), Paint::Line((0.0, h - 190.0), (0.0, h), &upwards));
    }
}

// Adds an empty edge and softens the picture. Three simple averages in a row look like a real blur.
fn blur(spots: &[u32], size: usize, edge: usize) -> Vec<u32> {
    const REACH: usize = 3;
    let whole = size + edge * 2;
    let mut sheet = vec![[0f32; 4]; whole * whole];
    for (i, spot) in spots.iter().enumerate() {
        let place = (i / size + edge) * whole + i % size + edge;
        sheet[place] = spot.to_le_bytes().map(|b| b as f32);
    }
    for _ in 0..3 {
        for step in [1, whole] {
            let from = sheet.clone();
            for row in 0..whole {
                for column in 0..whole {
                    let at = if step == 1 { column } else { row };
                    let place = row * whole + column;
                    let (first, last) = (at.saturating_sub(REACH), (at + REACH).min(whole - 1));
                    let mut sum = [0f32; 4];
                    for other in first..=last {
                        let spot = from[place + other * step - at * step];
                        for i in 0..4 {
                            sum[i] += spot[i];
                        }
                    }
                    sheet[place] = sum.map(|s| s / (REACH * 2 + 1) as f32);
                }
            }
        }
    }
    sheet.iter().map(|spot| u32::from_le_bytes(spot.map(|b| b as u8))).collect()
}
