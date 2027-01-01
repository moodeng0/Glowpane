//! The main window. It connects the buttons and sliders to the lights.

use std::collections::HashSet;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DELETE, VK_F2};

use super::canvas::*;
use super::color_picker::ColorPicker;
use super::device_pictures::{Movement, Picture};
use super::glass;
use super::keyboard_layout::Layout;
use super::live_input::LiveInput;
use super::look_picture::LookPicture;
use super::widgets::*;
use super::window::Cursor;
use crate::app::{Action, Shared};
use crate::lighting::device::{Device, Kind};
use crate::lighting::effects::{Effect, Look, Rgb, from_hsv, mix, to_hsv};
use crate::lighting::scenes::{self, Scene};
use crate::lighting::wifi;
use crate::settings::{SavedLook, SavedScene, wants_animation};
use crate::setup::{engine_setup, other_apps};

pub const SIZE: (f32, f32) = (1080.0, 800.0);
pub const SMALLEST: (f32, f32) = (900.0, 680.0);
pub const TITLE_BAR: f32 = 52.0;

const SIDE: f32 = 28.0; // empty space at the left, at the right and between the two halves
const RIGHT_WIDTH: f32 = 316.0;
const RIGHT_SCROLL: Id = id("right side");

pub struct MainWindow {
    look: Look,
    cards: Vec<Card>,
    left_out: HashSet<String>,
    effects: Vec<LookPicture>,
    scenes: Vec<Tile>,
    picker: ColorPicker,
    pub input: LiveInput,
    layout: Layout,
    logo: Vec<u32>,

    /// A version that's newer than this one.
    pub new_version: Option<String>,

    status: String,
    empty_text: &'static str,
    /// The button that starts or gets OpenRGB, when it's needed.
    fix: Option<&'static str>,
    is_getting_open_rgb: bool,

    /// Other lighting apps that are open, and when we last looked.
    others: Vec<&'static str>,
    looked_at: Option<Instant>,
    /// Still busy closing them.
    closing: Option<JoinHandle<()>>,
}

/// One device: its picture, its name, and whether you're changing it.
struct Card {
    device: Arc<Device>,
    is_included: bool,
    movement: Movement,
    /// When a newly found device starts sliding into place.
    arrives: Option<Instant>,
}

/// One scene button.
struct Tile {
    scene: Scene,
    picture: LookPicture,
    /// Which of your own scenes it is. Those can be renamed and deleted.
    own: Option<usize>,
    is_naming: bool,
    is_asking_to_delete: bool,
}

impl Card {
    fn can_be_included(&self) -> bool {
        self.device.light_count() > 0
    }

    fn is_wide(&self) -> bool {
        self.device.kind == Kind::Keyboard
    }
}

fn title_of(device: &Device) -> &'static str {
    match device.kind {
        Kind::Motherboard if device.has_headers() => "Fans",
        Kind::Motherboard => "Motherboard",
        Kind::Memory => "Memory",
        Kind::GraphicsCard => "Graphics card",
        Kind::Cooler => "Cooler",
        Kind::LedStrip => "Light strip",
        Kind::Keyboard => "Keyboard",
        Kind::Mouse => "Mouse",
        Kind::MouseMat => "Mouse pad",
        Kind::Headset => "Headset",
        Kind::HeadsetStand => "Headset stand",
        Kind::Gamepad => "Gamepad",
        Kind::Light => "Light",
        Kind::Speaker => "Speaker",
        Kind::Storage => "Storage",
        Kind::Case => "Case",
        Kind::Microphone => "Microphone",
        Kind::Keypad => "Keypad",
        Kind::Laptop => "Laptop",
        Kind::Monitor => "Monitor",
        Kind::Virtual | Kind::Accessory | Kind::Other => "Device",
    }
}

fn open_rgb_button() -> &'static str {
    if engine_setup::is_needed() { "Get OpenRGB" } else { "Start OpenRGB" }
}

impl MainWindow {
    pub fn new(shared: &Shared) -> MainWindow {
        let mut window = MainWindow {
            look: Look::new(Effect::Solid, Rgb::hex(0xFF0000)),
            cards: vec![],
            left_out: HashSet::new(),
            effects: Effect::ALL.iter().map(|_| LookPicture::default()).collect(),
            scenes: vec![],
            picker: ColorPicker::new(),
            input: LiveInput::default(),
            layout: Layout::new(),
            logo: vec![],
            new_version: None,
            status: "Looking for your devices…".into(),
            empty_text: "",
            fix: None,
            is_getting_open_rgb: false,
            others: vec![],
            looked_at: None,
            closing: None,
        };
        window.input.set_on(shared.settings.show_input);
        window.make_tiles(shared);
        window
    }

    fn included(&self) -> impl Iterator<Item = &Arc<Device>> {
        self.cards.iter().filter(|card| card.is_included).map(|card| &card.device)
    }

    /// Whether this is true for every device you're changing.
    fn all_included(&self, test: impl Fn(&Device) -> bool) -> bool {
        self.included().next().is_some() && self.included().all(|device| test(device))
    }

    // ---- Devices ----

    /// Call this after the list of devices changed.
    pub fn show_devices(&mut self, shared: &mut Shared) {
        let before = std::mem::take(&mut self.cards);
        // Only show what was really detected and has lights, or has fan headers you can set up.
        let mut devices = shared.engine.devices();
        devices.retain(|d| d.light_count() > 0 || d.has_headers());
        devices.sort_by_key(|d| match d.kind {
            Kind::Keyboard => 0,
            Kind::Mouse => 1,
            kind => 2 + kind as i32,
        });

        for (place, device) in devices.into_iter().enumerate() {
            let old = before.iter().find(|card| card.device.key == device.key);
            // Don't light up the bedroom because someone picked a color for their keyboard.
            let is_far = device.direct.as_ref().is_some_and(|direct| wifi::is_all_over_the_house(direct.address()));
            if old.is_none() && is_far && device.look().is_none() {
                self.left_out.insert(device.key.clone());
            }
            let is_included = device.light_count() > 0 && !self.left_out.contains(&device.key);
            // Fans that were just set up join in with everything else.
            if is_included && device.look().is_none() && old.is_some_and(|old| !old.can_be_included()) {
                device.set_look(self.look.clone(), true, shared.settings.fade_lights, None);
                shared.remember([(&*device, &self.look)]);
            }
            let is_new = old.is_none() && wants_animation();
            self.cards.push(Card {
                is_included,
                device,
                movement: Movement::default(),
                arrives: is_new.then(|| Instant::now() + Duration::from_millis(place as u64 * 55)),
            });
        }

        let ready = self.cards.iter().filter(|card| card.can_be_included()).count();
        self.status = if ready == 1 { "1 device ready".into() } else { format!("{ready} devices ready") };
        self.fix = None;
        if !shared.engine.has_open_rgb() {
            self.status += ". Other lights need OpenRGB";
            self.fix = Some(open_rgb_button());
        }
        self.empty_text = if self.cards.is_empty() { "No lights found. Plug in a device that has RGB lighting and it will show up here." } else { "" };

        // Show what the lights are doing now.
        let current = self.included().find_map(|device| device.look());
        if let Some(look) = current {
            self.show_look(look);
        }
    }

    pub fn show_disconnected(&mut self) {
        self.cards.clear();
        if self.is_getting_open_rgb {
            return;
        }
        self.status = "Can't reach your lights".into();
        self.fix = Some(open_rgb_button());
        self.empty_text = if engine_setup::is_needed() {
            "Glowpane uses a free program called OpenRGB to talk to your devices. Get it, and your devices will show up here."
        } else {
            "Glowpane uses OpenRGB to talk to your devices, and it isn't running."
        };
    }

    fn fix_connection(&mut self, shared: &mut Shared) {
        let Some(path) = engine_setup::open_rgb_path() else {
            self.is_getting_open_rgb = true;
            shared.actions.push(Action::GetOpenRgb);
            return;
        };
        if !crate::app::start_program(&path, "--server --startminimized") {
            self.status = "That didn't open. Try starting OpenRGB yourself.".into();
        }
        shared.engine.try_now();
    }

    pub fn show_setup_progress(&mut self, text: String) {
        if self.is_getting_open_rgb {
            self.status = text;
        }
    }

    pub fn finish_getting_open_rgb(&mut self, shared: &Shared, result: String) {
        self.is_getting_open_rgb = false;
        self.status = result;
        shared.engine.try_now();
    }

    // ---- Changing the lights ----

    /// Gives every included device a look. `look_for` picks a different one for some of them.
    fn change(&mut self, shared: &mut Shared, look: Look, is_final: bool, look_for: impl Fn(&Device) -> Look) {
        // Start them all at the same moment so they stay in step.
        let mut time = (look.effect != self.look.effect).then_some(0.0);
        let mut changed = vec![];
        for device in self.included() {
            let its = look_for(device);
            let is_same_effect = its.effect == look.effect;
            if is_same_effect && time.is_none() {
                time = Some(device.time());
            }
            // Dragging should feel instant, so only fade when you jump to something new.
            device.set_look(its.clone(), is_final, is_final && shared.settings.fade_lights, time.filter(|_| is_same_effect));
            changed.push((device.clone(), its));
        }
        if is_final {
            shared.remember(changed.iter().map(|(device, look)| (&**device, look)));
        }
        self.show_look(look);
    }

    // Moves the buttons and sliders to match a look, without changing any lights.
    fn show_look(&mut self, look: Look) {
        self.picker.set_color(look.color);
        self.look = look;
    }

    // ---- Scenes ----

    fn make_tiles(&mut self, shared: &Shared) {
        let tile = |scene, own| Tile { scene, picture: LookPicture::default(), own, is_naming: false, is_asking_to_delete: false };
        self.scenes = scenes::built_in().into_iter().map(|scene| tile(scene, None)).collect();
        let own = shared.settings.scenes.iter().enumerate().filter_map(|(i, saved)| Some(tile(saved.to_scene()?, Some(i))));
        self.scenes.extend(own);
    }

    fn save_scene(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let looks: Vec<_> = self.cards.iter().filter_map(|card| Some((card.device.key.clone(), card.device.look()?))).collect();
        let is_all_same = looks.iter().all(|(_, look)| *look == self.look);
        shared.settings.scenes.push(SavedScene {
            name: "My scene".into(),
            look: SavedLook::from(&self.look),
            devices: (!is_all_same).then(|| looks.iter().map(|(device, look)| (device.clone(), SavedLook::from(look))).collect()),
        });
        shared.settings.save();
        self.make_tiles(shared);
        self.start_naming(ui, self.scenes.len() - 1);
        ui.m.scroll_to(RIGHT_SCROLL, 1e6); // all the way down, so you can see it
    }

    fn start_naming(&mut self, ui: &mut Ui, place: usize) {
        self.scenes[place].is_naming = true;
        ui.m.set_focus(name_id(place));
    }

    // ---- Drawing ----

    pub fn frame(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let whole = ui.whole();
        ui.c.fill_rect(whole, glass::tint(&shared.settings));
        self.input.advance(ui.seconds);
        if shared.settings.ambient_glow {
            self.draw_glow(ui, shared);
        }
        self.title_bar(ui, shared);

        let top = TITLE_BAR + 8.0;
        let height = whole.h - top - 24.0;
        let right = rect(whole.w - SIDE - RIGHT_WIDTH, top, RIGHT_WIDTH, height);
        let left = rect(SIDE, top, right.x - SIDE * 2.0, height);
        let panel = rect(right.x - 11.0, right.y - 12.0, right.w + 27.0, right.h + 24.0);
        ui.c.fill(panel, 12.0, Color::argb(0x0DFFFFFF));
        ui.c.border(panel, 12.0, Color::argb(0x1AFFFFFF), 1.0);
        self.right_side(ui, shared, right);
        self.devices(ui, shared, left);
    }

    // Soft light on the glass. It follows your lights.
    fn draw_glow(&self, ui: &mut Ui, shared: &Shared) {
        let main = self.cards.iter().find(|card| card.is_included).or(self.cards.first());
        let shown = main.filter(|_| !shared.engine.lights_off()).map(|card| card.device.shown()).unwrap_or_default();
        let (w, h) = ui.size;
        for (middle, across, down, x, strength) in [((130.0, -20.0), 450.0, 310.0, 0.15, 0x5C), ((w - 70.0, h + 20.0), 410.0, 280.0, 0.85, 0x42)] {
            let color = Color::from(shown.at(x, 0.5));
            let light = [(0.0, color.alpha(strength)), (1.0, color.alpha(0))];
            ui.c.oval(middle, across, down, Paint::Round(middle, across, down, &light));
        }
    }

    fn title_bar(&mut self, ui: &mut Ui, shared: &mut Shared) {
        const LOGO: u32 = 96;
        if self.logo.is_empty() {
            self.logo = crate::app::logo_spots(LOGO);
        }
        if let Some(logo) = ui.c.moving_picture(id("logo"), LOGO, LOGO, Some(&self.logo)) {
            let area = rect(24.0, 10.0, 32.0, 32.0);
            ui.c.fill_rect(area, Paint::Picture(&logo, area, 1.0));
        }
        ui.c.text_left("Glowpane", rect(64.0, 0.0, 200.0, TITLE_BAR), TITLE, TEXT);

        // Settings, minimize, maximize and close
        let place = |from_right: f32| rect(ui.size.0 - 46.0 * from_right, 0.0, 46.0, 36.0);
        let (settings, minimize, maximize, close) = (place(4.0), place(3.0), place(2.0), place(1.0));
        let touch = ui.window_button(id("settings"), settings, None);
        ui.tip(id("settings"), touch, "Settings");
        if let Ok(icon) = ui.c.tools.kept_shape("M0,2.5 H16 M0,8 H16 M0,13.5 H16 M11,0 V5 M5,5.5 V10.5 M9,11 V16") {
            ui.c.push_shift(settings.x + 15.0, 10.0);
            ui.c.stroke_shape(&icon, TEXT, 1.5, Stroke::RoundEnds);
            ui.c.pop_move();
        }
        if touch.clicked {
            shared.actions.push(Action::OpenSettings);
        }
        if ui.window_button(id("minimize"), minimize, Some("\u{E921}")).clicked {
            shared.actions.push(Action::Minimize);
        }
        let symbol = if shared.is_maximized { "\u{E923}" } else { "\u{E922}" };
        if ui.window_button(id("maximize"), maximize, Some(symbol)).clicked {
            shared.actions.push(Action::Maximize);
        }
        if ui.window_button(id("close"), close, Some("\u{E8BB}")).clicked {
            shared.actions.push(Action::Close);
        }

        let mut right = settings.x;
        if let Some(version) = &self.new_version {
            let width = ui.button_width("Update");
            right -= width + 12.0;
            let area = rect(right, 10.0, width, 32.0);
            if ui.button(id("update"), area, "Update", true) {
                shared.actions.push(Action::ShowUpdateCard);
            }
            let hover = ui.mouse().is_some_and(|(x, y)| area.has(x, y));
            ui.tip(id("update"), Touch { hover, ..Default::default() }, &format!("Glowpane {version} is out"));
        }
        if let Some(text) = self.fix {
            let width = ui.button_width(text);
            right -= width + 12.0;
            if ui.button(id("fix"), rect(right, 10.0, width, 32.0), text, !self.is_getting_open_rgb) {
                self.fix_connection(shared);
            }
        }
        self.look_for_others();
        let mut warning = None;
        if !self.others.is_empty() && self.fix.is_none() {
            let is_closing = self.closing.is_some();
            let text = if self.others.len() == 1 { "Close it" } else { "Close them" };
            let width = ui.button_width(text);
            right -= width + 12.0;
            if ui.button(id("others"), rect(right, 10.0, width, 32.0), text, !is_closing) {
                self.closing = Some(std::thread::spawn(other_apps::close));
            }
            let names = if self.others.len() > 2 { "Other lighting apps".into() } else { other_apps::in_words(&self.others) };
            warning = Some(if is_closing { format!("Closing {names}…") } else { format!("{names} can make your lights flash") });
        }
        let status = warning.as_deref().or(shared.engine.wifi_hint()).unwrap_or(&self.status);
        ui.c.text_right(status, rect(0.0, 0.0, right - 16.0, TITLE_BAR), NORMAL, TEXT_SOFT);
    }

    fn look_for_others(&mut self) {
        let is_closed = self.closing.as_ref().is_some_and(JoinHandle::is_finished);
        if is_closed {
            self.closing = None;
        }
        if is_closed || self.looked_at.is_none_or(|at| at.elapsed() > Duration::from_secs(10)) {
            self.others = other_apps::open();
            self.looked_at = Some(Instant::now());
        }
    }

    // ---- Left side: your devices ----

    fn devices(&mut self, ui: &mut Ui, shared: &mut Shared, area: Rect) {
        let hint = if !self.cards.is_empty() && self.included().next().is_none() {
            "Nothing selected. Click a device to change it."
        } else {
            "Click to include or leave out"
        };
        heading(ui, area.x, area.y, area.w, "Devices", hint);

        let list = rect(area.x, area.y + 30.0, area.w, area.h - 30.0);
        if self.cards.is_empty() {
            const MOST: f32 = 380.0;
            let words = font(Face::Text, 14.0);
            let (_, tall) = ui.c.tools.measure_in(self.empty_text, words, MOST, 0.0, Fit::WrapCenter);
            let (x, y) = (list.x + (list.w - MOST) / 2.0, list.y + (list.h - tall) / 2.0);
            ui.c.text_in(self.empty_text, x, y, words, TEXT_SOFT, MOST, 0.0, Fit::WrapCenter);
            return;
        }

        let is_wide: Vec<bool> = self.cards.iter().map(Card::is_wide).collect();
        let (places, needed) = arrange(&is_wide, list.w, list.h);
        // A little wider than the list, to leave room for the scroll bar.
        ui.scroll(id("devices"), rect(list.x, list.y, list.w + 12.0, list.h), needed, |ui, top| {
            let places: Vec<Rect> = places.iter().map(|place| place.shift(list.x, top)).collect();
            let mut toggled = None;
            let mut touches = vec![];
            for (i, (card, place)) in self.cards.iter_mut().zip(&places).enumerate() {
                let frame = rect(place.x, place.y, place.w, place.h - 32.0);
                let touch = ui.touch(id("card") + i as u32 * 2, frame, card.can_be_included());
                ui.point_with(touch, Cursor::Hand);
                if touch.clicked {
                    toggled = Some(i);
                }
                // Under the cursor, the device pops out and leans towards it. Pressing pushes it halfway back in.
                let (mut pop, mut lean) = (0.0, (0.0, 0.0));
                if let (true, true, Some((x, y))) = (shared.settings.pop_on_hover, touch.hover, ui.mouse()) {
                    pop = if touch.held { 0.5 } else { 1.0 };
                    lean = (((x - frame.x) / frame.w * 2.0 - 1.0) as f64, ((y - frame.y) / frame.h * 2.0 - 1.0) as f64);
                }
                card.movement.advance(ui.seconds, pop, lean, shared.settings.spin_fans);
                touches.push((frame, touch));
            }
            // Devices that pop out are drawn last, so they go over the cards next to them.
            for popped in [false, true] {
                for (i, place) in places.iter().enumerate() {
                    if self.cards[i].movement.is_popped() == popped {
                        self.card(ui, shared, i, *place, touches[i].0, touches[i].1);
                    }
                }
            }
            if let Some(i) = toggled {
                self.toggle(i);
            }
        });
    }

    fn toggle(&mut self, place: usize) {
        let card = &mut self.cards[place];
        card.is_included = !card.is_included;
        if card.is_included {
            self.left_out.remove(&card.device.key);
        } else {
            self.left_out.insert(card.device.key.clone());
        }
        // With just one device left, show what it's doing.
        let included: Vec<_> = self.included().collect();
        if let [only] = included[..]
            && let Some(look) = only.look()
        {
            self.show_look(look);
        }
    }

    fn card(&mut self, ui: &mut Ui, shared: &mut Shared, place: usize, area: Rect, frame: Rect, touch: Touch) {
        // A newly found device slides into place.
        let card = &mut self.cards[place];
        let mut arrived = 1.0;
        if let Some(start) = card.arrives {
            let along = (Instant::now().saturating_duration_since(start).as_secs_f32() / 0.32).min(1.0);
            arrived = 1.0 - (1.0 - along).powi(3);
            if along >= 1.0 {
                card.arrives = None;
            }
        }
        let is_arriving = arrived < 1.0;
        if is_arriving {
            ui.c.push_shift(0.0, 18.0 * (1.0 - arrived));
            ui.c.push_layer(None, arrived);
        }

        let device = card.device.clone();
        let is_lit = device.light_count() > 0 && !shared.engine.lights_off();
        if !card.is_included {
            ui.c.push_layer(None, 0.5);
        }
        let shown = is_lit.then(|| device.shown());
        Picture { c: ui.c, device: &device, shown, input: &self.input, layout: &self.layout, movement: &card.movement }.draw(frame.grow(-4.0));
        if !card.is_included {
            ui.c.pop_layer();
        }
        // The frame has the colors of the lights, and enough white to stand out when they're dark.
        let edge = |x: f32| {
            let color = if is_lit { device.shown().at(x as f64, 0.5) } else { Rgb::BLACK };
            if color.is_dark() {
                return Color::hex(0xE6E6E6);
            }
            let (hue, strength, _) = to_hsv(color);
            mix(from_hsv(hue, strength, 1.0), Rgb::WHITE, 0.4).into()
        };
        if card.is_included {
            let colors = [0.0, 0.25, 0.5, 0.75, 1.0].map(|x| (x, edge(x)));
            ui.c.border(frame, 9.0, Paint::Line((frame.x, 0.0), (frame.right(), 0.0), &colors), 2.0);
        } else {
            ui.c.border(frame, 9.0, Color::argb(if touch.hover { 0x59FFFFFF } else { 0x1CFFFFFF }), if touch.hover { 2.0 } else { 1.0 });
        }
        if card.can_be_included() {
            let badge = rect(frame.right() - 28.0, frame.y + 10.0, 18.0, 18.0);
            if card.is_included {
                ui.c.fill(badge, 9.0, edge(1.0));
                if let Ok(tick) = ui.c.tools.kept_shape("M5.2,9.4 L8,12.2 L12.9,6.6") {
                    ui.c.push_shift(badge.x, badge.y);
                    ui.c.stroke_shape(&tick, Color::hex(0x141116), 1.8, Stroke::RoundEnds);
                    ui.c.pop_move();
                }
            } else {
                ui.c.border(badge, 9.0, Color::argb(0x80FFFFFF), 1.5);
            }
        }

        // Name row under the picture
        let row = rect(area.x + 4.0, area.bottom() - 26.0, area.w - 8.0, 26.0);
        let title = title_of(&device);
        ui.c.text_left(title, row, STRONG, TEXT);
        let mut right = row.right();
        if device.has_headers() {
            let width = ui.c.tools.measure("Set up", NORMAL).0.ceil() + 24.0;
            right -= width;
            if ui.button(id("set up") + place as u32 * 2, rect(right, row.y, width, 26.0), "Set up", true) {
                shared.actions.push(Action::SetUpHeaders(device.clone()));
            }
        }
        right -= 8.0;
        let lights = device.light_count();
        let count = match lights {
            0 => String::new(),
            _ if device.only_has_effects() && device.look().is_some_and(|look| look.effect == Effect::Solid && look != Look::off()) => "Effects only, no colors".into(),
            _ if device.look().is_some_and(|look| !device.can_show(look.effect)) => {
                if device.only_has_effects() { "Can't show this".into() } else { "Solid color only".into() }
            }
            1 => "1 light".into(),
            _ => format!("{lights} lights"),
        };
        ui.c.text_right(&count, rect(row.x, row.y, right - row.x, row.h), NORMAL, TEXT_SOFT);
        right -= ui.c.tools.measure(&count, NORMAL).0 + 8.0;
        let x = row.x + ui.c.tools.measure(title, STRONG).0 + 8.0;
        let name = if lights == 0 { "Not set up yet" } else { &device.name };
        ui.c.text_left(name, rect(x, row.y, (right - x).max(0.0), row.h), NORMAL, TEXT_SOFT);

        if is_arriving {
            ui.c.pop_layer();
            ui.c.pop_move();
        }
    }

    // ---- Right side: choose the lighting ----

    fn right_side(&mut self, ui: &mut Ui, shared: &mut Shared, area: Rect) {
        const EFFECT: f32 = 60.0;
        const SCENE: f32 = 64.0;
        let effect_rows = Effect::ALL.len().div_ceil(4) as f32;
        let scene_rows = (self.scenes.len() + 1).div_ceil(3) as f32;
        let content = 29.0 + (EFFECT * effect_rows - 3.0) + 65.0 + 42.0 + ColorPicker::HEIGHT + 39.0 + (SCENE * scene_rows - 3.0);

        // The extra room at the sides is for knobs and outlines at the edges.
        let view = rect(area.x - 12.0, area.y, area.w + SIDE, area.h);
        ui.scroll(RIGHT_SCROLL, view, content, |ui, top| {
            let (x, mut y) = (area.x, top);
            heading(ui, x, y, area.w, "Effect", "");
            y += 29.0 - 3.0;
            let across = (area.w + 10.0) / 4.0;
            for (i, effect) in Effect::ALL.into_iter().enumerate() {
                let cell = rect(x - 5.0 + (i % 4) as f32 * across, y + (i / 4) as f32 * EFFECT, across, EFFECT);
                self.effect_button(ui, shared, effect, i, cell.grow(-2.0));
            }
            y += EFFECT * effect_rows + 9.0;

            self.slider(ui, shared, "Speed", rect(x, y, area.w, 28.0));
            self.slider(ui, shared, "Brightness", rect(x, y + 28.0, area.w, 28.0));
            y += 56.0 + 12.0;

            let effect = self.look.effect;
            let hint = if !effect.uses_color() {
                &format!("{} brings its own colors", effect.name())
            } else if self.look.palette.is_some() {
                "Using a mix. Pick one to change it."
            } else {
                ""
            };
            heading(ui, x, y, area.w, "Color", hint);
            y += 30.0;
            if let Some(picked) = self.picker.frame(ui, x, y, area.w, effect.uses_color()) {
                let look = Look { color: picked.color, palette: None, ..self.look.clone() };
                self.change(shared, look.clone(), picked.is_final, |_| look.clone());
            }
            y += ColorPicker::HEIGHT + 11.0;

            heading(ui, x, y, area.w, "Scenes", "A finished look in one click");
            y += 28.0 - 3.0;
            let across = (area.w + 10.0) / 3.0;
            let cell = |i: usize| rect(x - 5.0 + (i % 3) as f32 * across, y + (i / 3) as f32 * SCENE, across, SCENE);
            let count = self.scenes.len();
            for i in 0..count {
                if i < self.scenes.len() {
                    self.scene_button(ui, shared, i, cell(i));
                }
            }
            self.add_button(ui, shared, cell(self.scenes.len()).grow(-5.0));
        });
    }

    fn effect_button(&mut self, ui: &mut Ui, shared: &mut Shared, effect: Effect, place: usize, area: Rect) {
        let is_current = self.all_included(|device| device.lock().look().is_some_and(|look| look.effect == effect));
        let number = id("effect") + place as u32 * 2;
        let touch = ui.touch(number, area, true);
        let look = Look { palette: self.look.palette.clone(), ..Look::new(effect, self.look.color) };
        picture_button(ui, touch, area, is_current, effect.name(), |ui, area| {
            self.effects[place].draw(ui.c, number, area, &look, None, ui.seconds);
        });
        if touch.clicked && !is_current {
            let look = Look { effect, ..self.look.clone() };
            self.change(shared, look.clone(), true, |_| look.clone());
        }
    }

    fn slider(&mut self, ui: &mut Ui, shared: &mut Shared, what: &str, row: Rect) {
        ui.c.text_left(what, row, NORMAL, TEXT);
        let area = rect(row.x + 84.0, row.y + 2.0, row.w - 84.0, 24.0);
        let is_speed = what == "Speed";
        let now = if is_speed { self.look.speed } else { self.look.brightness };
        let about = Range { min: if is_speed { 0.0 } else { 0.05 }, max: 1.0, small: 0.02, large: 0.1 };
        let slide = ui.slider(id(what), area, about, now, !is_speed || self.look.effect != Effect::Solid);

        // Only touch what the slider is for, so devices with different effects keep them.
        let main = self.look.clone();
        if slide.moved {
            let set = |look: Look| if is_speed { Look { speed: slide.value, ..look } } else { Look { brightness: slide.value, ..look } };
            self.change(shared, set(main.clone()), false, |device| set(device.look().unwrap_or(main.clone())));
        }
        if slide.settled {
            let main = self.look.clone();
            self.change(shared, main.clone(), true, |device| device.look().unwrap_or(main.clone()));
        }
    }

    fn scene_button(&mut self, ui: &mut Ui, shared: &mut Shared, place: usize, cell: Rect) {
        let area = cell.grow(-2.0);
        let (number, delete) = (id("scene") + place as u32 * 2, id("delete") + place as u32 * 2);
        let is_inside = ui.mouse().is_some_and(|(x, y)| cell.has(x, y)) || [number, delete].contains(&ui.m.focus);
        let is_naming = self.scenes[place].is_naming;
        let is_own = self.scenes[place].own.is_some();

        // The delete button sits on top, so it gets the click first. It takes two clicks, so a slip can't lose
        // your scene.
        let pill = (is_own && is_inside && !is_naming).then(|| {
            let text = if self.scenes[place].is_asking_to_delete { "Delete?" } else { "\u{D7}" };
            let width = (ui.c.tools.measure(text, font(Face::Text, 11.0)).0 + 12.0).max(20.0);
            let area = rect(cell.right() - 8.0 - width, cell.y + 8.0, width, 20.0);
            let touch = ui.touch(delete, area, true);
            (text, area, touch)
        });
        if pill.is_none() {
            self.scenes[place].is_asking_to_delete = false;
        }

        let touch = ui.touch(number, area, !is_naming);
        let scene = &self.scenes[place].scene;
        let is_current = self.all_included(|device| device.look().is_some_and(|look| look == scene.look_for(device)));
        let (look, name) = (scene.look.clone(), scene.name.clone());
        let art = (!is_own).then_some(name.as_str());
        picture_button(ui, touch, area, is_current, if is_naming { "" } else { &name }, |ui, area| {
            self.scenes[place].picture.draw(ui.c, number, area, &look, art, ui.seconds);
        });

        if is_own {
            ui.tip(number, touch, "Double-click to rename");
            if (touch.started && touch.double) || (touch.focused && ui.take_key(VK_F2)) {
                self.start_naming(ui, place);
                return;
            }
        }
        let mut wants_delete = is_own && touch.focused && ui.take_key(VK_DELETE);
        if let Some((text, area, touch)) = pill {
            ui.c.fill(area, 6.0, if touch.hover { Color::argb(0xF0625A66) } else { Color::argb(0xF0463F49) });
            ui.c.text_middle(text, area, font(Face::Text, 11.0), TEXT);
            ui.point_with(touch, Cursor::Hand);
            wants_delete |= touch.clicked;
        }

        if is_naming {
            let area = rect(cell.x + 7.0, cell.bottom() - 33.0, cell.w - 14.0, 26.0);
            let look = BoxLook { font: SMALL, padding: 6.0, back: Color::argb(0xE6131014), most: 18 };
            match ui.text_box(name_id(place), area, look, &name, true) {
                Typed::Nothing => {}
                Typed::Escape => self.scenes[place].is_naming = false,
                Typed::Enter(text) | Typed::Left(text) => self.rename(shared, place, text.trim()),
            }
        } else if wants_delete {
            if !std::mem::replace(&mut self.scenes[place].is_asking_to_delete, true) {
                return;
            }
            if let Some(own) = self.scenes[place].own {
                shared.settings.scenes.remove(own);
                shared.settings.save();
                self.make_tiles(shared);
            }
        } else if touch.clicked && !is_current {
            let scene = self.scenes[place].scene.clone();
            self.change(shared, scene.look.clone(), true, |device| scene.look_for(device));
        }
    }

    fn rename(&mut self, shared: &mut Shared, place: usize, name: &str) {
        let tile = &mut self.scenes[place];
        tile.is_naming = false;
        if name.is_empty() || name == tile.scene.name {
            return;
        }
        tile.scene.name = name.to_string();
        if let Some(own) = tile.own {
            shared.settings.scenes[own].name = name.to_string();
            shared.settings.save();
        }
    }

    fn add_button(&mut self, ui: &mut Ui, shared: &mut Shared, area: Rect) {
        let touch = ui.touch(id("add"), area, true);
        ui.point_with(touch, Cursor::Hand);
        ui.tip(id("add"), touch, "Keeps what your lights are doing now, so you can bring it back with one click");
        ui.c.fill(area, 6.0, if touch.hover { CONTROL } else { Color::argb(0x0DFFFFFF) });
        ui.c.dashed(area, 6.0, Color::argb(0x59FFFFFF), 1.2);
        let color = if touch.hover { TEXT } else { TEXT_SOFT };
        let (middle, y) = (area.x + area.w / 2.0, area.y + (area.h - 32.0) / 2.0);
        if let Ok(plus) = ui.c.tools.kept_shape("M0,5.5 H11 M5.5,0 V11") {
            ui.c.push_shift(middle - 5.5, y);
            ui.c.stroke_shape(&plus, color, 1.6, Stroke::RoundEnds);
            ui.c.pop_move();
        }
        ui.c.text_middle("Save this look", rect(area.x, y + 16.0, area.w, 16.0), SMALL, color);
        if touch.clicked {
            self.save_scene(ui, shared);
        }
    }
}

fn name_id(place: usize) -> Id {
    id("scene name") + place as u32 * 2
}

// A bold word, a softer hint, and a thin line that fills the rest.
fn heading(ui: &mut Ui, x: f32, y: f32, width: f32, title: &str, hint: &str) {
    let row = rect(x, y, width, 20.0);
    ui.c.text_left(title, row, HEADING, TEXT);
    let mut at = x + ui.c.tools.measure(title, HEADING).0;
    if !hint.is_empty() {
        at += 10.0;
        ui.c.text_left(hint, rect(at, y, x + width - at, 21.0), NORMAL, TEXT_SOFT);
        at += ui.c.tools.measure(hint, NORMAL).0;
    }
    at += 12.0;
    if at < x + width {
        ui.c.fill_rect(rect(at, y + 10.0, x + width - at, 1.0), HAIRLINE);
    }
}

// The frame and the name around a small moving picture.
fn picture_button(ui: &mut Ui, touch: Touch, area: Rect, is_current: bool, name: &str, draw: impl FnOnce(&mut Ui, Rect)) {
    ui.point_with(touch, Cursor::Hand);
    let picture = area.grow(-3.0);
    let fade = std::mem::replace(&mut ui.c.fade, if touch.hover || is_current { 1.0 } else { 0.85 });
    draw(ui, picture);
    if !name.is_empty() {
        ui.c.text_left(name, rect(picture.x + 7.0, picture.bottom() - 20.0, picture.w - 12.0, 17.0), SMALL_STRONG, TEXT);
    }
    ui.c.fade = fade;
    if is_current {
        ui.c.border(area, 9.0, Color::argb(0xE6FFFFFF), 2.0);
    } else if touch.hover {
        ui.c.border(area, 9.0, Color::argb(0x59FFFFFF), 2.0);
    }
}

/// Lays out the device cards two across. Keyboards get a full row. Cards stretch to fill the space, and when
/// there are too many to fit, the list scrolls instead. Gives back the places and the height they need.
fn arrange(is_wide: &[bool], width: f32, height: f32) -> (Vec<Rect>, f32) {
    const GAP: f32 = 16.0;
    const WIDE: f32 = 250.0;
    const NORMAL: f32 = 200.0;

    let mut rows: Vec<Vec<usize>> = vec![];
    let mut open: Option<usize> = None; // a row with room for one more
    for (card, wide) in is_wide.iter().enumerate() {
        match open {
            _ if *wide => rows.push(vec![card]),
            Some(row) => {
                rows[row].push(card);
                open = None;
            }
            None => {
                open = Some(rows.len());
                rows.push(vec![card]);
            }
        }
    }

    let least = |row: &Vec<usize>| if is_wide[row[0]] { WIDE } else { NORMAL };
    let gaps = GAP * rows.len().saturating_sub(1) as f32;
    let needed: f32 = rows.iter().map(least).sum();
    let grow = ((height - gaps) / needed.max(1.0)).max(1.0);

    let mut places = vec![Rect::default(); is_wide.len()];
    let mut top = 0.0;
    for row in &rows {
        // A single leftover card looks lost on its own, so it fills the row.
        let across = (width - GAP * (row.len() - 1) as f32) / row.len() as f32;
        let tall = least(row) * grow;
        for (i, card) in row.iter().enumerate() {
            places[*card] = rect(i as f32 * (across + GAP), top, across, tall);
        }
        top += tall + GAP;
    }
    (places, needed + gaps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_fill_the_space_without_touching() {
        // A keyboard, then a mouse, fans and two sticks of RAM.
        let (places, needed) = arrange(&[true, false, false, false, false], 680.0, 700.0);
        assert_eq!(needed, 250.0 + 200.0 * 2.0 + 32.0);
        assert_eq!(places[0].w, 680.0);
        assert!((places[4].bottom() - 700.0).abs() < 0.1);
        for (i, a) in places.iter().enumerate() {
            for b in &places[i + 1..] {
                assert!(a.right() <= b.x || b.right() <= a.x || a.bottom() <= b.y || b.bottom() <= a.y, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn a_leftover_card_fills_its_row_and_too_many_scroll() {
        let (places, _) = arrange(&[false, false, false], 600.0, 900.0);
        assert_eq!(places[2].w, 600.0);
        let (places, needed) = arrange(&[false; 9], 600.0, 500.0);
        assert!(needed > 500.0);
        assert_eq!(places[0].h, 200.0);
        assert!(arrange(&[], 600.0, 500.0).0.is_empty());
    }
}
