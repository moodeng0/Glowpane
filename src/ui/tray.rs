//! The small icon near the clock, with its right-click menu. Its hidden window also hears things that aren't about
//! any one window, such as the PC being locked.

use std::cell::Cell;

use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

use super::window::{Event, icon, push};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    Open,
    LightsOff,
    Exit,
}

const ICON_USED: u32 = WM_APP + 1;
/// Sent by other threads when they've left a letter for the window.
pub const WAKE_UP: u32 = WM_APP + 2;
const MENU_TIMER: usize = 2;
/// Someone picked the icon with the keyboard.
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

thread_local! {
    static LIGHTS_OFF: Cell<bool> = const { Cell::new(false) };
    static ICONS_RESTARTED: Cell<u32> = const { Cell::new(0) };
}

/// The hidden window that listens.
pub struct Host(pub HWND);

impl Host {
    pub fn new() -> Result<Host> {
        unsafe {
            let program = GetModuleHandleW(None)?;
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(answer),
                hInstance: program.into(),
                lpszClassName: w!("GlowpaneHost"),
                ..Default::default()
            };
            RegisterClassExW(&class);
            ICONS_RESTARTED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
            let window = CreateWindowExW(WS_EX_TOOLWINDOW, w!("GlowpaneHost"), w!("Glowpane"), WS_POPUP, 0, 0, 0, 0, None, None, Some(program.into()), None)?;
            let _ = WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION);
            Ok(Host(window))
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            let _ = WTSUnRegisterSessionNotification(self.0);
            let _ = DestroyWindow(self.0);
        }
    }
}

pub struct Tray {
    host: HWND,
}

impl Tray {
    pub fn new(host: &Host) -> Tray {
        let tray = Tray { host: host.0 };
        tray.show();
        tray
    }

    fn about(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.host, uID: 1, ..Default::default() }
    }

    /// Adds the icon. It's needed again if Windows' taskbar restarts.
    pub fn show(&self) {
        let mut about = self.about();
        about.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        about.uCallbackMessage = ICON_USED;
        about.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        write(&mut about.szTip, "Glowpane");
        unsafe {
            about.hIcon = icon(GetSystemMetrics(SM_CXSMICON));
            let _ = Shell_NotifyIconW(NIM_ADD, &about);
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &about);
        }
    }

    pub fn tip(&self, title: &str, text: &str) {
        let mut about = self.about();
        about.uFlags = NIF_INFO;
        write(&mut about.szInfoTitle, title);
        write(&mut about.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &about);
        }
    }

    /// Whether "Lights off" has a tick next to it.
    pub fn set_lights_off(&self, off: bool) {
        LIGHTS_OFF.set(off);
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.about());
        }
    }
}

fn write(to: &mut [u16], text: &str) {
    let last = to.len() - 1;
    for (place, letter) in to[..last].iter_mut().zip(text.encode_utf16()) {
        *place = letter;
    }
}

unsafe extern "system" fn answer(host: HWND, message: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    match message {
        ICON_USED => match (b.0 & 0xFFFF) as u32 {
            NIN_SELECT | NIN_KEYSELECT => push(host, Event::Tray(Choice::Open)),
            WM_CONTEXTMENU => {
                if let Some(choice) = ask(host, a.0 as i16 as i32, (a.0 >> 16) as i16 as i32) {
                    push(host, Event::Tray(choice));
                }
            }
            _ => {}
        },
        WAKE_UP => push(host, Event::Woken),
        // The menu stops everything else while it's open, so this keeps the pictures moving.
        WM_TIMER => crate::app::keep_going(),
        WM_WTSSESSION_CHANGE => match a.0 as u32 {
            WTS_SESSION_LOCK => push(host, Event::Locked(true)),
            WTS_SESSION_UNLOCK => push(host, Event::Locked(false)),
            _ => {}
        },
        WM_DEVICECHANGE => push(host, Event::Plugged),
        WM_ENDSESSION if a.0 != 0 => push(host, Event::SignOut),
        _ if message != 0 && message == ICONS_RESTARTED.get() => push(host, Event::TrayGone),
        _ => return unsafe { DefWindowProcW(host, message, a, b) },
    }
    LRESULT(0)
}

fn ask(host: HWND, x: i32, y: i32) -> Option<Choice> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let ticked = if LIGHTS_OFF.get() { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("Open Glowpane"));
        let _ = AppendMenuW(menu, MF_STRING | ticked, 2, w!("Lights off"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, 3, w!("Exit"));

        let _ = SetForegroundWindow(host); // without this, the menu stays open when you click somewhere else
        SetTimer(Some(host), MENU_TIMER, 15, None);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, None, host, None);
        let _ = KillTimer(Some(host), MENU_TIMER);
        let _ = DestroyMenu(menu);
        match picked.0 {
            1 => Some(Choice::Open),
            2 => Some(Choice::LightsOff),
            3 => Some(Choice::Exit),
            _ => None,
        }
    }
}
