//! The buttons, sliders, boxes and scroll bars. The whole window is described again for every frame: calling
//! `button` both draws the button and tells you whether it was just clicked.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

use super::canvas::*;
use super::window::{Button, Cursor, Event};

// ---- Colors shared by the whole app ----

pub const TEXT: Color = Color::hex(0xF4F0F3);
pub const TEXT_SOFT: Color = Color::hex(0xABA3AA);
pub const HAIRLINE: Color = Color::argb(0x26FFFFFF);
pub const CONTROL: Color = Color::argb(0x1CFFFFFF);
pub const CONTROL_HOVER: Color = Color::argb(0x2EFFFFFF);

pub const NORMAL: Font = font(Face::Text, 13.0);
pub const STRONG: Font = font(Face::Bold, 13.0);
pub const SMALL: Font = font(Face::Text, 12.0);
pub const SMALL_STRONG: Font = font(Face::Bold, 12.0);
pub const HEADING: Font = font(Face::Bold, 15.0);
pub const TITLE: Font = font(Face::Bold, 18.0);

/// Tells one control from another. Each needs its own.
pub type Id = u32;

pub const fn id(name: &str) -> Id {
    let (bytes, mut hash, mut i) = (name.as_bytes(), 0x811C_9DC5u32, 0);
    while i < bytes.len() {
        hash = (hash ^ bytes[i] as u32).wrapping_mul(0x0100_0193);
        i += 1;
    }
    hash | 1
}

// ---- What happened since the last frame ----

#[derive(Clone, Copy, PartialEq)]
pub struct Key {
    pub key: VIRTUAL_KEY,
    pub down: bool,
    pub shift: bool,
    pub ctrl: bool,
}

#[derive(Default)]
pub struct Input {
    pressed: bool,
    double: bool,
    released: bool,
    lost: bool,
    wheel: f32,
    pub keys: Vec<Key>,
    letters: String,
}

/// What a window remembers between frames.
pub struct Memory {
    mouse: Option<(f32, f32)>,
    captured: Id,
    pub focus: Id,
    shows_ring: bool,
    order: Vec<Id>, // for the Tab key
    edit: Option<Edit>,
    finished_edit: Option<(Id, String)>,
    scrolls: HashMap<Id, f32>,
    grabbed_bar: Option<(Id, f32)>,
    hovered: Option<(Id, Instant)>,
    /// Controls in the title bar, so the window doesn't move when you use them.
    pub controls: Vec<Rect>,
    pub cursor: Cursor,
    /// When to draw again even if nothing happens, such as for a blinking line in a text box.
    pub wake: Option<Instant>,
}

impl Default for Memory {
    fn default() -> Memory {
        Memory {
            mouse: None,
            captured: 0,
            focus: 0,
            shows_ring: false,
            order: vec![],
            edit: None,
            finished_edit: None,
            scrolls: HashMap::new(),
            grabbed_bar: None,
            hovered: None,
            controls: vec![],
            cursor: Cursor::Arrow,
            wake: None,
        }
    }
}

impl Memory {
    pub fn mouse_is_here(&self) -> bool {
        self.mouse.is_some()
    }

    /// Takes events up to the next click or release, so a very fast click never gets lost.
    pub fn digest(&mut self, inbox: &mut VecDeque<Event>) -> Input {
        let mut input = Input::default();
        while let Some(event) = inbox.pop_front() {
            match event {
                Event::Move(x, y) => self.mouse = Some((x, y)),
                Event::Leave => self.mouse = None,
                Event::Down(Button::Left, double) => {
                    (input.pressed, input.double) = (true, double);
                    break;
                }
                Event::Up(Button::Left) => {
                    input.released = true;
                    break;
                }
                Event::LostMouse if self.captured != 0 || self.grabbed_bar.is_some() => {
                    input.lost = true;
                    break;
                }
                Event::Wheel(by) => input.wheel += by,
                // Letters come after keys, so a key pressed after a letter has to wait for the next frame.
                Event::Key { down: true, .. } if !input.letters.is_empty() => {
                    inbox.push_front(event);
                    break;
                }
                Event::Key { key, down, shift, ctrl, .. } => {
                    if key == VK_TAB && down && !ctrl {
                        self.move_focus(shift);
                        break;
                    }
                    input.keys.push(Key { key, down, shift, ctrl });
                }
                Event::Letter(letter) => input.letters.push(letter),
                _ => {}
            }
        }
        input
    }

    fn move_focus(&mut self, back: bool) {
        let count = self.order.len();
        if count == 0 {
            return;
        }
        let next = match (self.order.iter().position(|id| *id == self.focus), back) {
            (Some(at), false) => (at + 1) % count,
            (Some(at), true) => (at + count - 1) % count,
            (None, false) => 0,
            (None, true) => count - 1,
        };
        self.set_focus(self.order[next]);
        self.shows_ring = true;
    }

    pub fn set_focus(&mut self, id: Id) {
        if self.focus != id {
            if let Some(edit) = self.edit.take() {
                self.finished_edit = Some((edit.id, edit.text.into_iter().collect()));
            }
            self.focus = id;
        }
        self.shows_ring = false;
    }

    fn wake_in(&mut self, wait: Duration) {
        self.wake_at(Instant::now() + wait);
    }

    pub fn wake_at(&mut self, at: Instant) {
        self.wake = Some(self.wake.map_or(at, |w| w.min(at)));
    }

    pub fn scroll_to(&mut self, id: Id, to: f32) {
        self.scrolls.insert(id, to);
    }
}

/// How the mouse (or the keyboard) is using a control right now.
#[derive(Clone, Copy, Default)]
pub struct Touch {
    pub hover: bool,
    pub held: bool,
    pub started: bool,
    pub clicked: bool,
    pub double: bool,
    pub let_go: bool,
    pub focused: bool,
}

pub struct Ui<'a> {
    pub c: &'a mut Canvas,
    pub m: &'a mut Memory,
    pub input: Input,
    pub size: (f32, f32),
    /// How long since the last frame.
    pub seconds: f64,
    clips: Vec<Rect>,
    rings: Vec<Rect>,
    tip: Option<String>,
    is_tip_waiting: bool,
    used_wheel: bool,
}

impl<'a> Ui<'a> {
    pub fn new(c: &'a mut Canvas, m: &'a mut Memory, input: Input, size: (f32, f32), seconds: f64) -> Ui<'a> {
        m.order.clear();
        m.controls.clear();
        m.cursor = Cursor::Arrow;
        m.wake = None;
        Ui { c, m, input, size, seconds, clips: vec![], rings: vec![], tip: None, is_tip_waiting: false, used_wheel: false }
    }

    pub fn whole(&self) -> Rect {
        rect(0.0, 0.0, self.size.0, self.size.1)
    }

    pub fn mouse(&self) -> Option<(f32, f32)> {
        self.m.mouse
    }

    /// Draws the things that go on top of everything else.
    pub fn finish(mut self) {
        // Clicking an empty spot lets go of whatever was selected.
        if self.input.pressed && self.m.captured == 0 && self.m.grabbed_bar.is_none() {
            self.m.set_focus(0);
        }
        if self.input.released || self.input.lost {
            self.m.captured = 0;
            self.m.grabbed_bar = None;
        }
        for area in std::mem::take(&mut self.rings) {
            self.c.outline(area.grow(3.0), 10.0, Color::WHITE, 2.0);
        }
        if !self.is_tip_waiting {
            self.m.hovered = None;
        }
        if let (Some(tip), Some((x, y))) = (self.tip.take(), self.m.mouse) {
            const MOST: f32 = 280.0;
            let (w, h) = self.c.tools.measure_in(&tip, SMALL, MOST, 0.0, Fit::Wrap);
            let (w, h) = (w + 18.0, h + 12.0);
            let below = y + 22.0;
            let y = if below + h > self.size.1 - 6.0 { y - h - 8.0 } else { below };
            let area = rect(x.min(self.size.0 - w - 6.0).max(6.0), y, w, h);
            self.c.fill(area, 6.0, Color::hex(0x2B262D));
            self.c.border(area, 6.0, Color::argb(0x40FFFFFF), 1.0);
            self.c.text_in(&tip, area.x + 9.0, area.y + 6.0, SMALL, TEXT, MOST, 0.0, Fit::Wrap);
        }
    }

    // ---- The basis for every control ----

    fn is_over(&self, area: Rect) -> bool {
        self.m.mouse.is_some_and(|(x, y)| area.has(x, y) && self.clips.iter().all(|clip| clip.has(x, y)))
    }

    pub fn touch(&mut self, id: Id, area: Rect, enabled: bool) -> Touch {
        let mut touch = self.touch_with_mouse(id, area, enabled);
        if touch.focused {
            touch.clicked |= self.take_key(VK_RETURN) || self.take_key(VK_SPACE);
        }
        touch
    }

    // The same, but Enter and Space don't count as a click. Text boxes need those keys.
    fn touch_with_mouse(&mut self, id: Id, area: Rect, enabled: bool) -> Touch {
        if !enabled {
            if self.m.focus == id {
                self.m.set_focus(0);
            }
            return Touch::default();
        }
        self.m.order.push(id);
        self.m.controls.push(area);

        let is_free = self.m.captured == 0 && self.m.grabbed_bar.is_none();
        let over = self.is_over(area);
        let mut touch = Touch { hover: over && (is_free || self.m.captured == id), ..Default::default() };
        if touch.hover && self.input.pressed && is_free {
            self.m.captured = id;
            self.m.set_focus(0);
            (touch.started, touch.double) = (true, self.input.double);
        }
        touch.held = self.m.captured == id;
        if touch.held && (self.input.released || self.input.lost) {
            touch.let_go = true;
            touch.clicked = over && self.input.released;
        }
        touch.focused = self.m.focus == id;
        if touch.focused && self.m.shows_ring {
            self.rings.push(area);
        }
        touch
    }

    /// True if a key was just pressed. It won't be true for anything else after this.
    pub fn take_key(&mut self, key: VIRTUAL_KEY) -> bool {
        let before = self.input.keys.len();
        self.input.keys.retain(|k| !(k.key == key && k.down));
        before != self.input.keys.len()
    }

    fn key_let_go(&self, keys: &[VIRTUAL_KEY]) -> bool {
        self.input.keys.iter().any(|k| !k.down && keys.contains(&k.key))
    }

    pub fn point_with(&mut self, touch: Touch, cursor: Cursor) {
        if touch.hover || touch.held {
            self.m.cursor = cursor;
        }
    }

    /// A small explanation that appears after a moment.
    pub fn tip(&mut self, id: Id, touch: Touch, text: &str) {
        const WAIT: Duration = Duration::from_millis(700);
        if !touch.hover || touch.held {
            return;
        }
        self.is_tip_waiting = true;
        match self.m.hovered {
            Some((before, since)) if before == id => {
                if since.elapsed() >= WAIT {
                    self.tip = Some(text.to_string());
                } else {
                    self.m.wake_in(WAIT - since.elapsed());
                }
            }
            _ => {
                self.m.hovered = Some((id, Instant::now()));
                self.m.wake_in(WAIT);
            }
        }
    }

    // ---- Buttons ----

    pub fn button_width(&self, text: &str) -> f32 {
        self.c.tools.measure(text, NORMAL).0.ceil() + 32.0
    }

    pub fn button(&mut self, id: Id, area: Rect, text: &str, enabled: bool) -> bool {
        let touch = self.touch(id, area, enabled);
        self.c.fill(area, 6.0, if touch.hover { CONTROL_HOVER } else { CONTROL });
        self.c.text_middle(text, area, NORMAL, if enabled { TEXT } else { TEXT_SOFT });
        touch.clicked
    }

    /// The light button for what you most likely want.
    pub fn main_button(&mut self, id: Id, area: Rect, text: &str) -> bool {
        let touch = self.touch(id, area, true);
        self.c.fill(area, 6.0, Color::hex(if touch.held { 0xD6D0D5 } else if touch.hover { 0xFFFFFF } else { 0xF0ECEF }));
        self.c.text_middle(text, area, STRONG, Color::hex(0x1A171B));
        touch.clicked
    }

    /// Minimize, maximize and close. `symbol` is a letter from Windows' own set of icons.
    pub fn window_button(&mut self, id: Id, area: Rect, symbol: Option<&str>) -> Touch {
        let touch = self.touch(id, area, true);
        self.m.order.pop(); // the Tab key skips these
        if touch.hover {
            self.c.fill_rect(area, CONTROL_HOVER);
        }
        if let Some(symbol) = symbol {
            self.c.text_middle(symbol, area, font(Face::Icons, 11.0), TEXT);
        }
        touch
    }

    pub fn check_box(&mut self, id: Id, x: f32, y: f32, text: &str, on: bool, enabled: bool) -> Touch {
        let width = self.c.tools.measure(text, NORMAL).0.ceil();
        let area = rect(x, y, width + 25.0, 18.0);
        let touch = self.touch(id, area, enabled);
        self.point_with(touch, Cursor::Hand);
        let fade = std::mem::replace(&mut self.c.fade, if enabled { 1.0 } else { 0.4 });
        let mark = rect(x, y + 1.0, 16.0, 16.0);
        if on {
            self.c.fill(mark, 4.0, TEXT);
            if let Ok(tick) = self.c.tools.kept_shape("M3.6,7.9 L6.4,10.8 L12,4.6") {
                self.c.push_shift(mark.x + 0.2, mark.y + 0.3);
                self.c.stroke_shape(&tick, Color::hex(0x1A171B), 1.8, Stroke::RoundEnds);
                self.c.pop_move();
            }
        } else {
            self.c.border(mark, 4.0, if touch.hover { Color::WHITE } else { TEXT_SOFT }, 1.2);
        }
        self.c.text_left(text, rect(x + 25.0, y, width + 4.0, 18.0), NORMAL, TEXT);
        self.c.fade = fade;
        touch
    }

    /// A row where one is always chosen, such as Glass / Solid. Returns the one you picked, if you picked one.
    pub fn switch(&mut self, name: Id, area: Rect, sides: &[&str], chosen: usize) -> Option<usize> {
        self.c.fill(area, 7.0, Color::argb(0x40000000));
        let part = (area.w - 4.0) / sides.len() as f32;
        let mut picked = None;
        for (i, text) in sides.iter().enumerate() {
            let side = rect(area.x + 2.0 + part * i as f32, area.y + 2.0, part, area.h - 4.0);
            let touch = self.touch(name + i as u32 * 2, side, true);
            self.point_with(touch, Cursor::Hand);
            let is_chosen = chosen == i;
            if is_chosen {
                self.c.fill(side, 5.0, CONTROL_HOVER);
            }
            self.c.text_middle(text, side, if is_chosen { STRONG } else { NORMAL }, if is_chosen || touch.hover { TEXT } else { TEXT_SOFT });
            if touch.clicked && !is_chosen {
                picked = Some(i);
            }
        }
        picked
    }

    // ---- Sliders ----

    pub fn slider(&mut self, id: Id, area: Rect, about: Range, value: f64, enabled: bool) -> Slide {
        const KNOB: f32 = 14.0;
        let touch = self.touch(id, area, enabled);
        self.point_with(touch, Cursor::Hand);
        let mut slide = Slide { value, moved: false, settled: touch.let_go };
        let Range { min, max, small, large } = about;

        if touch.started {
            self.m.set_focus(id);
        }
        if touch.held
            && let Some((x, _)) = self.m.mouse
        {
            let amount = ((x - area.x - KNOB / 2.0) / (area.w - KNOB).max(1.0)).clamp(0.0, 1.0);
            slide.value = min + amount as f64 * (max - min);
        }
        if touch.focused {
            let steps = [
                (VK_LEFT, -small),
                (VK_DOWN, -small),
                (VK_RIGHT, small),
                (VK_UP, small),
                (VK_NEXT, -large),
                (VK_PRIOR, large),
                (VK_HOME, min - max),
                (VK_END, max - min),
            ];
            for (key, step) in steps {
                if self.take_key(key) {
                    slide.value += step;
                }
            }
            slide.settled |= self.key_let_go(&steps.map(|s| s.0));
        }
        slide.value = slide.value.clamp(min, max);
        slide.moved = slide.value != value;

        let fade = std::mem::replace(&mut self.c.fade, if enabled { 1.0 } else { 0.35 });
        let amount = if max > min { ((slide.value - min) / (max - min)) as f32 } else { 0.0 };
        let middle = area.y + area.h / 2.0;
        let knob = area.x + KNOB / 2.0 + amount * (area.w - KNOB);
        self.c.fill(rect(area.x, middle - 2.0, area.w, 4.0), 2.0, Color::argb(0x4DFFFFFF));
        self.c.fill(rect(area.x, middle - 2.0, knob - area.x, 4.0), 2.0, TEXT);
        self.c.oval((knob, middle), KNOB / 2.0, KNOB / 2.0, TEXT);
        self.c.fade = fade;
        slide
    }

    /// For the color square and strip: where the mouse is on it (0 to 1 each way) while you drag.
    pub fn drag(&mut self, id: Id, area: Rect, cursor: Cursor, enabled: bool) -> (Option<(f64, f64)>, Touch) {
        let touch = self.touch(id, area, enabled);
        self.point_with(touch, cursor);
        if touch.started {
            self.m.set_focus(id);
        }
        let at = self.m.mouse.filter(|_| touch.held && !touch.let_go);
        (at.map(|(x, y)| (((x - area.x) / area.w).clamp(0.0, 1.0) as f64, ((y - area.y) / area.h).clamp(0.0, 1.0) as f64)), touch)
    }

    /// The arrow keys, for a control you moved to with Tab: steps across, steps down, and whether you let go.
    pub fn arrows(&mut self, touch: Touch) -> (f64, f64, bool) {
        if !touch.focused {
            return (0.0, 0.0, false);
        }
        let step = |ui: &mut Self, less, more| ui.take_key(more) as i32 as f64 - ui.take_key(less) as i32 as f64;
        let (x, y) = (step(self, VK_LEFT, VK_RIGHT), step(self, VK_UP, VK_DOWN));
        (x, y, self.key_let_go(&[VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN]))
    }

    // ---- Scrolling ----

    /// A part of the window that scrolls when there's too much to fit. `draw` gets the place to start drawing.
    pub fn scroll(&mut self, id: Id, view: Rect, content: f32, draw: impl FnOnce(&mut Ui, f32)) {
        let most = (content - view.h).max(0.0);
        if most < 1.0 {
            self.m.scrolls.remove(&id);
            draw(self, view.y);
            return;
        }

        let over = self.is_over(view);
        let mut at = self.m.scrolls.get(&id).copied().unwrap_or(0.0);
        if over && !self.used_wheel && self.input.wheel != 0.0 {
            at -= self.input.wheel * 60.0;
            self.used_wheel = true;
        }

        // The bar at the right
        let length = (view.h * view.h / content).max(30.0);
        let track = rect(view.right() - 10.0, view.y, 10.0, view.h);
        let at_top = |at: f32| view.y + at.clamp(0.0, most) / most * (view.h - length);
        let bar = rect(track.x, at_top(at), track.w, length);
        if self.input.pressed && self.is_over(track) && self.m.captured == 0
            && let Some((_, y)) = self.m.mouse
        {
            let hold = if bar.has(track.x, y) { y - bar.y } else { length / 2.0 };
            self.m.grabbed_bar = Some((id, hold));
        }
        if let (Some((grabbed, hold)), Some((_, y))) = (self.m.grabbed_bar, self.m.mouse)
            && grabbed == id
        {
            at = (y - hold - view.y) / (view.h - length) * most;
        }
        at = at.clamp(0.0, most);
        self.m.scrolls.insert(id, at);

        self.c.push_clip(view);
        self.clips.push(view);
        draw(self, view.y - at);
        self.clips.pop();
        self.c.pop_clip();
        self.c.fill(rect(view.right() - 4.0, at_top(at), 4.0, length), 2.0, Color::argb(0x66FFFFFF));
    }

    // ---- Typing ----

    pub fn text_box(&mut self, id: Id, area: Rect, look: BoxLook, text: &str, enabled: bool) -> Typed {
        let is_editing = self.m.focus == id;
        let edit = self.m.edit.take_if(|_| is_editing);
        let touch = self.touch_with_mouse(id, area, enabled);
        self.point_with(touch, Cursor::Text);
        if touch.started {
            self.m.set_focus(id);
        }
        if edit.is_some() {
            self.m.edit = edit; // clicking inside the box you're typing in keeps what you typed
        }
        let mut typed = Typed::Nothing;
        if self.m.finished_edit.as_ref().is_some_and(|(done, _)| *done == id) {
            typed = self.m.finished_edit.take().map_or(Typed::Nothing, |(_, text)| Typed::Left(text));
        }

        let inside = rect(area.x + look.padding, area.y, area.w - look.padding * 2.0, area.h);
        self.c.fill(area, 6.0, look.back);
        if self.m.focus != id || !enabled {
            self.c.text_left(text, inside, look.font, TEXT);
            return typed;
        }
        self.c.border(area, 6.0, Color::argb(0xB3FFFFFF), 1.0);

        let mut edit = match self.m.edit.take() {
            Some(edit) if edit.id == id => edit,
            _ => Edit::new(id, text),
        };
        let tools = self.c.tools.clone();
        let width_to = |edit: &Edit, end: usize| tools.measure(&edit.text[..end].iter().collect::<String>(), look.font).0;

        // Mouse: click to move the line, drag to select, double-click for everything
        if touch.held
            && let Some((x, _)) = self.m.mouse
        {
            let x = x - inside.x + edit.scroll;
            let nearest = (0..=edit.text.len()).min_by_key(|i| ((width_to(&edit, *i) - x).abs() * 10.0) as i32).unwrap_or(0);
            if touch.double {
                edit.select_all();
            } else if touch.started {
                (edit.caret, edit.anchor, edit.is_dragging) = (nearest, nearest, true);
            } else if edit.is_dragging {
                edit.caret = nearest;
            }
        } else {
            edit.is_dragging = false;
        }

        for key in std::mem::take(&mut self.input.keys) {
            if key.down {
                match key.key {
                    VK_RETURN => typed = Typed::Enter(edit.text.iter().collect()),
                    VK_ESCAPE => typed = Typed::Escape,
                    _ => edit.press(key, look.most),
                }
            }
        }
        for letter in std::mem::take(&mut self.input.letters).chars() {
            edit.insert(&letter.to_string(), look.most);
        }

        // Keep the line in view, then draw
        let caret = width_to(&edit, edit.caret);
        edit.scroll = edit.scroll.clamp((caret - inside.w + 2.0).max(0.0), caret);
        let (from, to) = (width_to(&edit, edit.caret.min(edit.anchor)), width_to(&edit, edit.caret.max(edit.anchor)));
        let whole: String = edit.text.iter().collect();
        let height = tools.measure("X", look.font).1;
        let top = inside.y + (inside.h - height) / 2.0;
        self.c.push_clip(inside.grow(1.0));
        if from != to {
            self.c.fill_rect(rect(inside.x + from - edit.scroll, top, to - from, height), Color::argb(0x663D8BFF));
        }
        self.c.text(&whole, inside.x - edit.scroll, top, look.font, TEXT);
        const BLINK: u128 = 530;
        if (edit.since.elapsed().as_millis() / BLINK).is_multiple_of(2) {
            self.c.fill_rect(rect(inside.x + caret - edit.scroll, top + 1.0, 1.2, height - 2.0), TEXT);
        }
        self.c.pop_clip();
        self.m.wake_in(Duration::from_millis(BLINK as u64));

        if typed == Typed::Nothing || matches!(typed, Typed::Left(_)) {
            self.m.edit = Some(edit);
        } else {
            self.m.edit = None;
            self.m.focus = 0;
        }
        typed
    }
}

#[derive(Clone, Copy)]
pub struct Range {
    pub min: f64,
    pub max: f64,
    /// How far one press of an arrow key goes, and one of Page Up.
    pub small: f64,
    pub large: f64,
}

pub struct Slide {
    pub value: f64,
    pub moved: bool,
    /// True once you let go.
    pub settled: bool,
}

#[derive(Clone, Copy)]
pub struct BoxLook {
    pub font: Font,
    pub padding: f32,
    pub back: Color,
    /// The most letters that fit.
    pub most: usize,
}

#[derive(Debug, PartialEq)]
pub enum Typed {
    Nothing,
    Enter(String),
    Escape,
    /// You clicked or moved somewhere else.
    Left(String),
}

struct Edit {
    id: Id,
    text: Vec<char>,
    caret: usize,
    anchor: usize, // the other end of the selection
    scroll: f32,
    is_dragging: bool,
    since: Instant,
}

impl Edit {
    fn new(id: Id, text: &str) -> Edit {
        let text: Vec<char> = text.chars().collect();
        Edit { id, caret: text.len(), anchor: 0, text, scroll: 0.0, is_dragging: false, since: Instant::now() }
    }

    fn select_all(&mut self) {
        (self.anchor, self.caret) = (0, self.text.len());
    }

    fn selected(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    fn remove_selected(&mut self) {
        let range = self.selected();
        self.caret = range.start;
        self.anchor = range.start;
        self.text.drain(range);
    }

    fn insert(&mut self, text: &str, most: usize) {
        self.remove_selected();
        for letter in text.chars().filter(|c| !c.is_control()) {
            if self.text.len() < most {
                self.text.insert(self.caret, letter);
                self.caret += 1;
            }
        }
        self.anchor = self.caret;
        self.since = Instant::now();
    }

    fn press(&mut self, key: Key, most: usize) {
        self.since = Instant::now();
        let is_empty = self.selected().is_empty();
        let go = |edit: &mut Edit, to: usize| {
            edit.caret = to;
            if !key.shift {
                edit.anchor = to;
            }
        };
        match key.key {
            VK_LEFT if !is_empty && !key.shift => go(self, self.selected().start),
            VK_RIGHT if !is_empty && !key.shift => go(self, self.selected().end),
            VK_LEFT => go(self, self.caret.saturating_sub(1)),
            VK_RIGHT => go(self, (self.caret + 1).min(self.text.len())),
            VK_HOME => go(self, 0),
            VK_END => go(self, self.text.len()),
            VK_BACK | VK_DELETE => {
                if is_empty {
                    self.anchor = if key.key == VK_BACK { self.caret.saturating_sub(1) } else { (self.caret + 1).min(self.text.len()) };
                }
                self.remove_selected();
            }
            VK_A if key.ctrl => self.select_all(),
            VK_C | VK_X if key.ctrl && !is_empty => {
                copy(&self.text[self.selected()].iter().collect::<String>());
                if key.key == VK_X {
                    self.remove_selected();
                }
            }
            VK_V if key.ctrl => {
                if let Some(text) = paste() {
                    self.insert(&text, most);
                }
            }
            _ => {}
        }
    }
}

// ---- Copy and paste ----

const PLAIN_TEXT: u32 = 13;

fn copy(text: &str) {
    let letters: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, letters.len() * 2) {
            let place = GlobalLock(memory).cast::<u16>();
            if !place.is_null() {
                place.copy_from_nonoverlapping(letters.as_ptr(), letters.len());
                let _ = GlobalUnlock(memory);
                let _ = SetClipboardData(PLAIN_TEXT, Some(HANDLE(memory.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

fn paste() -> Option<String> {
    unsafe {
        OpenClipboard(None).ok()?;
        let text = GetClipboardData(PLAIN_TEXT).ok().and_then(|memory| {
            let memory = HGLOBAL(memory.0);
            let place = GlobalLock(memory).cast::<u16>();
            if place.is_null() {
                return None;
            }
            let length = (0..4096).take_while(|i| *place.add(*i) != 0).count();
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(place, length));
            let _ = GlobalUnlock(memory);
            Some(text)
        });
        let _ = CloseClipboard();
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(edit: &mut Edit, key: VIRTUAL_KEY, shift: bool) {
        edit.press(Key { key, down: true, shift, ctrl: false }, 7);
    }

    fn text(edit: &Edit) -> String {
        edit.text.iter().collect()
    }

    #[test]
    fn typing_replaces_what_is_selected_and_stops_at_the_limit() {
        let mut edit = Edit::new(1, "#FF0000");
        edit.insert("#00ff7caaaa", 7);
        assert_eq!(text(&edit), "#00ff7c");
        press(&mut edit, VK_BACK, false);
        press(&mut edit, VK_HOME, false);
        press(&mut edit, VK_DELETE, false);
        assert_eq!(text(&edit), "00ff7");
        press(&mut edit, VK_RIGHT, true);
        press(&mut edit, VK_RIGHT, true);
        press(&mut edit, VK_BACK, false);
        assert_eq!((text(&edit).as_str(), edit.caret), ("ff7", 0));
        press(&mut edit, VK_LEFT, false);
        press(&mut edit, VK_BACK, false);
        assert_eq!(text(&edit), "ff7");
    }

    #[test]
    fn fast_clicks_and_typing_stay_in_order() {
        let mut memory = Memory::default();
        let key = |key, down| Event::Key { key, place: 0, down, shift: false, ctrl: false };
        let mut inbox = VecDeque::from([key(VK_A, true), Event::Letter('a'), key(VK_A, false), key(VK_RETURN, true)]);
        let first = memory.digest(&mut inbox);
        assert!(first.letters == "a" && first.keys.iter().all(|k| k.key == VK_A)); // Enter comes after the letter
        assert_eq!(memory.digest(&mut inbox).keys[0].key, VK_RETURN);

        let mut inbox = VecDeque::from([Event::Move(5.0, 5.0), Event::Down(Button::Left, false), Event::Up(Button::Left)]);
        let first = memory.digest(&mut inbox);
        assert!(first.pressed && !first.released);
        let second = memory.digest(&mut inbox);
        assert!(!second.pressed && second.released);
    }

    #[test]
    fn every_name_gets_its_own_number() {
        let names = ["speed", "brightness", "settings", "minimize", "maximize", "close", "fix", "hex", "square", "strip"];
        let numbers: std::collections::HashSet<_> = names.iter().map(|n| id(n)).collect();
        assert_eq!(numbers.len(), names.len());
    }
}
