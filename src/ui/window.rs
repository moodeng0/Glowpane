//! A window without Windows' own title bar. It turns what Windows says into simple events and draws the frames.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Once;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

use super::canvas::{Rect, Tools, rect};
use super::surface::Surface;
use super::widgets::{Memory, Ui};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cursor {
    Arrow,
    Hand,
    Cross,
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Move(f32, f32),
    Leave,
    Down(Button, bool),
    Up(Button),
    LostMouse,
    Wheel(f32),
    /// `place` is where the key sits on the keyboard, whatever is printed on it.
    Key { key: VIRTUAL_KEY, place: i32, down: bool, shift: bool, ctrl: bool },
    Letter(char),
    Active(bool),
    Resized,
    Zoomed,
    Close,
    /// Something in the tray menu, or a click on the icon.
    Tray(super::tray::Choice),
    TrayGone,
    Locked(bool),
    SignOut,
    Woken,
    /// Something was plugged in or unplugged.
    Plugged,
}

// What a window has to know to answer Windows straight away, without asking the rest of the app.
#[derive(Default)]
struct Chrome {
    scale: f32,
    caption: f32,
    can_resize: bool,
    smallest: (f32, f32),
    controls: Vec<Rect>, // buttons in the title bar, where dragging shouldn't move the window
    cursor: Option<Cursor>,
    tracks_mouse: bool,
    is_message: bool,
}

thread_local! {
    static EVENTS: RefCell<VecDeque<(isize, Event)>> = RefCell::default();
    static CHROME: RefCell<HashMap<isize, Chrome>> = RefCell::default();
}

pub fn push(window: HWND, event: Event) {
    EVENTS.with_borrow_mut(|events| events.push_back((window.0 as isize, event)));
}

pub fn take_events() -> VecDeque<(isize, Event)> {
    EVENTS.take()
}

/// What to make.
pub struct Plan<'a> {
    pub title: &'a str,
    pub size: (f32, f32),
    pub smallest: Option<(f32, f32)>,
    pub caption: f32,
    /// A small window that belongs to a bigger one.
    pub owner: Option<HWND>,
    /// A message in the corner near the clock. It stays on top but never takes over the keyboard.
    pub is_message: bool,
}

pub struct Window {
    pub handle: HWND,
    pub memory: Memory,
    pub inbox: VecDeque<Event>,
    pub is_active: bool,
    surface: Option<Surface>,
    scale: f32,
    is_message: bool,
}

impl Drop for Window {
    fn drop(&mut self) {
        self.surface = None;
        CHROME.with_borrow_mut(|all| all.remove(&(self.handle.0 as isize)));
        unsafe {
            let _ = DestroyWindow(self.handle);
        }
    }
}

pub fn icon(size: i32) -> HICON {
    unsafe {
        let program = GetModuleHandleW(None).unwrap_or_default();
        LoadImageW(Some(program.into()), PCWSTR(1 as _), IMAGE_ICON, size, size, LR_SHARED).map(|h| HICON(h.0)).unwrap_or_default()
    }
}

impl Window {
    pub fn new(plan: Plan) -> Result<Window> {
        static CLASS: Once = Once::new();
        CLASS.call_once(|| unsafe {
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_DBLCLKS,
                lpfnWndProc: Some(answer),
                hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
                hIcon: icon(GetSystemMetrics(SM_CXICON)),
                hIconSm: icon(GetSystemMetrics(SM_CXSMICON)),
                lpszClassName: w!("GlowpaneWindow"),
                ..Default::default()
            };
            RegisterClassExW(&class);
        });

        let can_resize = plan.smallest.is_some();
        // Leaving out WS_SYSMENU stops Windows drawing its own buttons on the glass.
        let mut style = WS_CAPTION | WS_CLIPCHILDREN;
        if plan.owner.is_none() && !plan.is_message {
            style |= WS_MINIMIZEBOX;
        } else {
            style |= WS_POPUP;
        }
        if can_resize {
            style |= WS_THICKFRAME | WS_MAXIMIZEBOX;
        }
        let mut more = WS_EX_NOREDIRECTIONBITMAP;
        if plan.is_message {
            more |= WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        }

        unsafe {
            let handle = CreateWindowExW(
                more,
                w!("GlowpaneWindow"),
                &HSTRING::from(plan.title),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                100,
                100,
                plan.owner,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            let mut window = Window {
                handle,
                memory: Memory::default(),
                inbox: VecDeque::new(),
                is_active: false,
                surface: None,
                scale: scale_of(plan.owner.unwrap_or(handle)),
                is_message: plan.is_message,
            };

            // Put it in the middle of its owner, or of the screen. Make it fit small screens too.
            let screen = work_area(plan.owner.unwrap_or(handle));
            let least = plan.smallest.map_or(plan.size.1, |smallest| smallest.1);
            let height = plan.size.1.min(((screen.bottom - screen.top) as f32 / window.scale - 16.0).max(least));
            let (w, h) = ((plan.size.0 * window.scale) as i32, (height * window.scale) as i32);
            let mut around = screen;
            if let Some(owner) = plan.owner {
                let _ = GetWindowRect(owner, &mut around);
            }
            let x = ((around.left + around.right - w) / 2).clamp(screen.left, (screen.right - w).max(screen.left));
            let y = ((around.top + around.bottom - h) / 2).clamp(screen.top, (screen.bottom - h).max(screen.top));
            let gap = (12.0 * window.scale) as i32;
            let (x, y) = if plan.is_message { (screen.right - w - gap, screen.bottom - h - gap) } else { (x, y) };
            CHROME.with_borrow_mut(|all| {
                let chrome = Chrome {
                    scale: window.scale,
                    caption: plan.caption,
                    can_resize,
                    smallest: plan.smallest.unwrap_or_default(),
                    is_message: plan.is_message,
                    ..Default::default()
                };
                all.insert(handle.0 as isize, chrome);
            });
            let _ = SetWindowPos(handle, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
            window.scale = scale_of(handle);
            Ok(window)
        }
    }

    pub fn is_shown(&self) -> bool {
        unsafe { IsWindowVisible(self.handle).as_bool() && !IsIconic(self.handle).as_bool() }
    }

    pub fn is_maximized(&self) -> bool {
        unsafe { IsZoomed(self.handle).as_bool() }
    }

    /// Shows it and brings it to the front.
    pub fn open(&self) {
        unsafe {
            if crate::system::test_mode().is_some() {
                // Tests stay off the edge of the screen and never take over the keyboard.
                let _ = SetWindowPos(self.handle, Some(HWND_BOTTOM), -4000, 100, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                let _ = ShowWindow(self.handle, SW_SHOWNOACTIVATE);
                return;
            }
            if self.is_message {
                let _ = ShowWindow(self.handle, SW_SHOWNOACTIVATE);
                return;
            }
            let _ = ShowWindow(self.handle, if IsIconic(self.handle).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(self.handle);
        }
    }

    pub fn hide(&mut self) {
        unsafe {
            let _ = ShowWindow(self.handle, SW_HIDE);
        }
        self.surface = None;
    }

    pub fn minimize(&self) {
        unsafe {
            let _ = ShowWindow(self.handle, SW_MINIMIZE);
        }
    }

    pub fn maximize_or_restore(&self) {
        unsafe {
            let _ = ShowWindow(self.handle, if self.is_maximized() { SW_RESTORE } else { SW_MAXIMIZE });
        }
    }

    pub fn set_enabled(&self, on: bool) {
        unsafe {
            let _ = EnableWindow(self.handle, on);
        }
    }

    /// Gives back the memory used for drawing. The next frame gets it again.
    pub fn forget_surface(&mut self) {
        self.surface = None;
    }

    fn pixels(&self) -> (i32, i32) {
        let mut area = RECT::default();
        unsafe {
            let _ = GetClientRect(self.handle, &mut area);
        }
        (area.right, area.bottom)
    }

    /// Passes on what happened since last time and draws the window. True means there's more to do right away.
    pub fn frame(&mut self, tools: &Rc<Tools>, seconds: f64, draw: impl FnOnce(&mut Ui)) -> bool {
        let pixels = self.pixels();
        if pixels.0 < 1 || pixels.1 < 1 {
            return false;
        }
        let scale = scale_of(self.handle);
        if scale != self.scale {
            self.scale = scale;
            self.surface = None;
        }
        if self.surface.is_none() {
            self.surface = Surface::new(self.handle, pixels, scale * 96.0, tools.clone()).ok();
        }
        let Some(surface) = &mut self.surface else { return false };

        let size = (pixels.0 as f32 / scale, pixels.1 as f32 / scale);
        let input = self.memory.digest(&mut self.inbox);
        let memory = &mut self.memory;
        let drawn = surface.resize(pixels).and_then(|_| {
            surface.draw(|canvas| {
                let mut ui = Ui::new(canvas, memory, input, size, seconds);
                draw(&mut ui);
                ui.finish();
            })
        });
        if drawn.is_err() {
            self.surface = None; // it's made again for the next frame
        }

        CHROME.with_borrow_mut(|all| {
            if let Some(chrome) = all.get_mut(&(self.handle.0 as isize)) {
                chrome.scale = scale;
                chrome.controls.clear();
                chrome.controls.extend(self.memory.controls.iter().filter(|area| area.y < chrome.caption));
                if chrome.cursor != Some(self.memory.cursor) {
                    chrome.cursor = Some(self.memory.cursor);
                    if self.memory.mouse_is_here() {
                        unsafe { SetCursor(Some(shape_of(self.memory.cursor))) };
                    }
                }
            }
        });
        !self.inbox.is_empty() || drawn.is_err()
    }
}

fn scale_of(window: HWND) -> f32 {
    unsafe { GetDpiForWindow(window).max(96) as f32 / 96.0 }
}

fn work_area(near: HWND) -> RECT {
    unsafe {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(near, MONITOR_DEFAULTTOPRIMARY), &mut info);
        info.rcWork
    }
}

fn shape_of(cursor: Cursor) -> HCURSOR {
    let name = match cursor {
        Cursor::Arrow => IDC_ARROW,
        Cursor::Hand => IDC_HAND,
        Cursor::Cross => IDC_CROSS,
        Cursor::Text => IDC_IBEAM,
    };
    unsafe { LoadCursorW(None, name).unwrap_or_default() }
}

fn with_chrome<T>(window: HWND, f: impl FnOnce(&mut Chrome) -> T) -> Option<T> {
    CHROME.with(|all| all.try_borrow_mut().ok()?.get_mut(&(window.0 as isize)).map(f))
}

fn is_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0 as i32) < 0 }
}

const MOVING_TIMER: usize = 1;

// Windows calls this for everything that happens to a window.
unsafe extern "system" fn answer(window: HWND, message: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    unsafe {
        let (low, high) = (b.0 as i16 as i32, (b.0 >> 16) as i16 as i32);
        let handled = LRESULT(0);
        // Where the mouse is, for the mouse messages
        let mouse_at = || {
            let scale = with_chrome(window, |c| c.scale).unwrap_or(1.0);
            Event::Move(low as f32 / scale, high as f32 / scale)
        };
        match message {
            // ---- The frame. Our picture fills the whole window, right to the edges. ----
            WM_NCCALCSIZE if a.0 != 0 => {
                if IsZoomed(window).as_bool() {
                    // Windows pushes a maximized window slightly past the screen edges, so pull it back in.
                    let dpi = GetDpiForWindow(window);
                    let extra = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                    let (x, y) = (GetSystemMetricsForDpi(SM_CXFRAME, dpi) + extra, GetSystemMetricsForDpi(SM_CYFRAME, dpi) + extra);
                    let area = &mut (*(b.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0];
                    (area.left, area.top, area.right, area.bottom) = (area.left + x, area.top + y, area.right - x, area.bottom - y);
                }
                return handled;
            }
            WM_NCHITTEST => {
                let mut at = POINT { x: low, y: high };
                let _ = ScreenToClient(window, &mut at);
                let mut size = RECT::default();
                let _ = GetClientRect(window, &mut size);
                let is_maximized = IsZoomed(window).as_bool();
                return LRESULT(with_chrome(window, |c| place_of(c, at, size, is_maximized)).unwrap_or(HTCLIENT) as isize);
            }
            WM_NCACTIVATE => {
                // Windows only blurs behind windows that are in use, so a message says it always is.
                let looks_active = a.0 != 0 || with_chrome(window, |c| c.is_message) == Some(true);
                return DefWindowProcW(window, message, WPARAM(looks_active as usize), LPARAM(-1)); // -1 stops the old frame being drawn
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_GETMINMAXINFO => {
                if let Some((scale, smallest)) = with_chrome(window, |c| (c.scale, c.smallest)) {
                    let info = &mut *(b.0 as *mut MINMAXINFO);
                    info.ptMinTrackSize = POINT { x: (smallest.0 * scale) as i32, y: (smallest.1 * scale) as i32 };
                }
                return handled;
            }
            WM_SETCURSOR if (b.0 & 0xFFFF) as u32 == HTCLIENT => {
                let cursor = with_chrome(window, |c| c.cursor).flatten().unwrap_or(Cursor::Arrow);
                SetCursor(Some(shape_of(cursor)));
                return LRESULT(1);
            }

            // ---- Size ----
            WM_SIZE => {
                push(window, Event::Resized);
                crate::app::keep_going();
            }
            WM_DPICHANGED => {
                let to = &*(b.0 as *const RECT);
                with_chrome(window, |c| c.scale = (a.0 & 0xFFFF) as f32 / 96.0);
                let _ = SetWindowPos(window, None, to.left, to.top, to.right - to.left, to.bottom - to.top, SWP_NOZORDER | SWP_NOACTIVATE);
                push(window, Event::Zoomed);
                return handled;
            }
            // While you drag a window, Windows takes over. The timer keeps the pictures moving.
            WM_ENTERSIZEMOVE => {
                SetTimer(Some(window), MOVING_TIMER, 15, None);
            }
            WM_EXITSIZEMOVE => {
                let _ = KillTimer(Some(window), MOVING_TIMER);
            }
            WM_TIMER => {
                crate::app::keep_going();
                return handled;
            }

            // ---- Mouse ----
            WM_MOUSEMOVE => {
                with_chrome(window, |c| {
                    if !std::mem::replace(&mut c.tracks_mouse, true) && crate::system::test_mode().is_none() {
                        let mut ask = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: window, dwHoverTime: 0 };
                        let _ = TrackMouseEvent(&mut ask);
                    }
                });
                push(window, mouse_at());
                return handled;
            }
            WM_MOUSELEAVE => {
                with_chrome(window, |c| c.tracks_mouse = false);
                push(window, Event::Leave);
                return handled;
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                SetCapture(window);
                push(window, mouse_at());
                push(window, Event::Down(Button::Left, message == WM_LBUTTONDBLCLK));
                return handled;
            }
            WM_LBUTTONUP => {
                push(window, mouse_at());
                push(window, Event::Up(Button::Left));
                let _ = ReleaseCapture();
                return handled;
            }
            WM_CAPTURECHANGED => push(window, Event::LostMouse),
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => push(window, Event::Down(Button::Right, false)),
            WM_RBUTTONUP => push(window, Event::Up(Button::Right)),
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => push(window, Event::Down(Button::Middle, false)),
            WM_MBUTTONUP => push(window, Event::Up(Button::Middle)),
            WM_XBUTTONDOWN | WM_XBUTTONDBLCLK => push(window, Event::Down(side_button(a), false)),
            WM_XBUTTONUP => push(window, Event::Up(side_button(a))),
            WM_MOUSEWHEEL => {
                push(window, Event::Wheel((a.0 >> 16) as i16 as f32 / 120.0));
                return handled;
            }

            // ---- Keyboard ----
            WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
                let key = VIRTUAL_KEY(a.0 as u16);
                let down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
                push(window, Event::Key { key, place: super::live_input::key_from(b.0), down, shift: is_down(VK_SHIFT), ctrl: is_down(VK_CONTROL) });
                // Tapping Alt or F10 would open an invisible menu that swallows the next key.
                if key == VK_MENU || key == VK_F10 {
                    return handled;
                }
            }
            WM_CHAR => {
                if let Some(letter) = char::from_u32(a.0 as u32).filter(|c| !c.is_control()) {
                    push(window, Event::Letter(letter));
                }
                return handled;
            }

            WM_ACTIVATE => push(window, Event::Active(a.0 & 0xFFFF != 0)),
            WM_CLOSE => {
                push(window, Event::Close);
                return handled;
            }
            _ => {}
        }
        DefWindowProcW(window, message, a, b)
    }
}

fn side_button(a: WPARAM) -> Button {
    if (a.0 >> 16) & 0xFFFF == 1 { Button::Back } else { Button::Forward }
}

// Which part of the window a spot belongs to: an edge you can drag, the title bar, or the inside.
fn place_of(chrome: &Chrome, at: POINT, size: RECT, is_maximized: bool) -> u32 {
    let (x, y) = (at.x as f32 / chrome.scale, at.y as f32 / chrome.scale);
    let area = rect(0.0, 0.0, size.right as f32 / chrome.scale, size.bottom as f32 / chrome.scale);
    if chrome.can_resize && !is_maximized {
        const EDGE: f32 = 6.0;
        let (left, right) = (x < EDGE, x >= area.w - EDGE);
        let (top, bottom) = (y < EDGE, y >= area.h - EDGE);
        match (left, right, top, bottom) {
            (true, _, true, _) => return HTTOPLEFT,
            (_, true, true, _) => return HTTOPRIGHT,
            (true, _, _, true) => return HTBOTTOMLEFT,
            (_, true, _, true) => return HTBOTTOMRIGHT,
            (true, ..) => return HTLEFT,
            (_, true, ..) => return HTRIGHT,
            (_, _, true, _) => return HTTOP,
            (.., true) => return HTBOTTOM,
            _ => {}
        }
    }
    let is_on_control = chrome.controls.iter().any(|control| control.has(x, y));
    if y < chrome.caption && !is_on_control { HTCAPTION } else { HTCLIENT }
}
