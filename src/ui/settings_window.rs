//! The settings window. Every change is applied and saved right away.

use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;

use super::canvas::*;
use super::glass;
use super::widgets::*;
use crate::app::{Action, Shared};
use crate::settings::{self, Settings, Updates};
use crate::system;

pub const SIZE: (f32, f32) = (460.0, 610.0);

pub struct SettingsWindow {
    starts_with_windows: bool, // Windows keeps this one, and asking it for every frame would be slow
}

const LEFT: f32 = 24.0;
const COLUMN: f32 = LEFT + 120.0;
const ROW: f32 = 28.0;

impl SettingsWindow {
    pub fn new() -> SettingsWindow {
        SettingsWindow { starts_with_windows: settings::starts_with_windows() }
    }

    pub fn frame(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let whole = ui.whole();
        ui.c.fill_rect(whole, glass::tint(&shared.settings));
        ui.c.text_left("Settings", rect(LEFT, 18.0, 300.0, 24.0), TITLE, TEXT);
        let right = whole.w - LEFT;
        ui.c.text_right(&format!("Version {}", system::VERSION), rect(LEFT, 20.0, right - LEFT, 22.0), NORMAL, TEXT_SOFT);
        let mut y = 62.0;

        label(ui, y, "Startup");
        if ui.check_box(id("start"), COLUMN, y, "Start with Windows", self.starts_with_windows, true).clicked {
            self.starts_with_windows = !self.starts_with_windows;
            settings::set_starts_with_windows(self.starts_with_windows, &system::this_program());
        }
        y += ROW;
        let mut changed = tick(ui, COLUMN + 25.0, y, "Start hidden in the tray", &mut shared.settings.start_hidden, self.starts_with_windows);
        y += ROW + 6.0;

        label(ui, y, "Closing");
        let mut group = |y: &mut f32, rows: &mut [(&str, &mut bool)]| {
            for (text, on) in rows {
                changed |= tick(ui, COLUMN, *y, text, on, true);
                *y += ROW;
            }
        };
        let s = &mut shared.settings;
        group(&mut y, &mut [("Minimize to the tray when closed", &mut s.keep_running_when_closed), ("Turn lights off when I exit", &mut s.lights_off_on_exit)]);
        y += 6.0;
        let lighting = y;
        group(
            &mut y,
            &mut [
                ("Bring back my lighting when it starts", &mut s.restore_lighting),
                ("Fade when the lighting changes", &mut s.fade_lights),
                ("Turn lights off while the PC is locked", &mut s.lights_off_when_locked),
            ],
        );
        label(ui, lighting, "Lighting");
        let (text, wifi) = ("Find lights on my Wi-Fi", id("Find lights on my Wi-Fi"));
        let touch = ui.check_box(wifi, COLUMN, y, text, s.find_wifi_lights, true);
        ui.tip(wifi, touch, "Works with Philips Hue, Nanoleaf, Govee, LIFX, WiZ, WLED, Yeelight and Kasa. For Govee and Yeelight, switch on LAN Control in their app first. Click Allow if Windows asks.");
        if touch.clicked {
            s.find_wifi_lights = !s.find_wifi_lights;
            changed = true;
        }
        y += ROW + 8.0;

        label(ui, y + 7.0, "Look");
        if let Some(side) = ui.switch(id("look"), rect(COLUMN, y, right - COLUMN, 32.0), &["Glass", "Solid"], !s.use_glass as usize) {
            s.use_glass = side == 0;
            changed = true;
        }
        y += 42.0;

        label(ui, y + 3.0, "Transparency");
        let about = Range { min: 0.0, max: 100.0, small: 1.0, large: 10.0 };
        let slide = ui.slider(id("transparency"), rect(COLUMN, y, right - COLUMN - 44.0, 24.0), about, s.transparency, s.use_glass);
        if slide.moved {
            s.transparency = slide.value;
        }
        changed |= slide.settled;
        ui.c.text_right(&format!("{:.0}%", s.transparency), rect(COLUMN, y, right - COLUMN, 24.0), NORMAL, TEXT);
        y += 34.0;
        changed |= tick(ui, COLUMN, y, "Ambient light behind the window", &mut s.ambient_glow, true);
        y += 34.0;

        label(ui, y, "Pictures");
        changed |= tick(ui, COLUMN, y, "Spin the fans", &mut s.spin_fans, true);
        changed |= tick(ui, COLUMN, y + ROW, "Pop out when I point at a device", &mut s.pop_on_hover, true);
        let (text, input) = ("Show my key presses and clicks", id("Show my key presses and clicks"));
        let touch = ui.check_box(input, COLUMN, y + ROW * 2.0, text, s.show_input, true);
        ui.tip(input, touch, "Only while Glowpane is the window in front. Nothing is saved.");
        if touch.clicked {
            s.show_input = !s.show_input;
            changed = true;
        }
        y += ROW * 3.0 + 6.0;

        const WAYS: [Updates; 3] = [Updates::Ask, Updates::Automatic, Updates::Off];
        label(ui, y + 7.0, "New versions");
        let now = WAYS.iter().position(|way| *way == s.updates).unwrap_or(0);
        if let Some(picked) = ui.switch(id("updates"), rect(COLUMN, y, right - COLUMN, 32.0), &["Ask me", "Automatic", "Off"], now) {
            s.updates = WAYS[picked];
            changed = true;
        }
        y += 32.0 + 18.0;

        let (reset, exit, close) = (ui.button_width("Reset"), ui.button_width("Exit Glowpane"), ui.button_width("Close"));
        if ui.button(id("reset"), rect(LEFT, y, reset, 32.0), "Reset", true) {
            self.reset(&mut shared.settings);
            changed = true;
        }
        if ui.button(id("exit"), rect(LEFT + reset + 8.0, y, exit, 32.0), "Exit Glowpane", true) {
            shared.actions.push(Action::Quit);
        }
        let report = ui.button_width("Device report");
        if ui.button(id("report"), rect(LEFT + reset + exit + 16.0, y, report, 32.0), "Device report", true) {
            shared.actions.push(Action::ShowDeviceReport);
        }
        if ui.button(id("close"), rect(right - close, y, close, 32.0), "Close", true) || ui.take_key(VK_ESCAPE) {
            shared.actions.push(Action::CloseDialog);
        }

        if changed {
            shared.settings.save();
            shared.actions.push(Action::ApplySettings);
        }
    }

    // Puts these options back to how they came. Your lighting is kept.
    fn reset(&mut self, now: &mut Settings) {
        settings::set_starts_with_windows(false, &system::this_program());
        self.starts_with_windows = false;
        *now = Settings {
            looks: std::mem::take(&mut now.looks),
            scenes: std::mem::take(&mut now.scenes),
            has_shown_tray_tip: now.has_shown_tray_tip,
            said_later_to: std::mem::take(&mut now.said_later_to),
            ..Settings::default()
        };
    }
}

fn label(ui: &mut Ui, y: f32, text: &str) {
    ui.c.text_left(text, rect(LEFT, y, 116.0, 18.0), NORMAL, TEXT_SOFT);
}

fn tick(ui: &mut Ui, x: f32, y: f32, text: &str, on: &mut bool, enabled: bool) -> bool {
    let clicked = ui.check_box(id(text), x, y, text, *on, enabled).clicked;
    *on ^= clicked;
    clicked
}
