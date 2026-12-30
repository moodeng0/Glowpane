//! How two copies of Glowpane talk to each other: named signals that any of your programs can set off.

use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::{CreateEventW, EVENT_MODIFY_STATE, OpenEventW, SetEvent};
use windows::core::HSTRING;

/// The app listens for this and exits when it hears it.
pub const CLOSE: &str = "Glowpane.Close";
pub const OPEN: &str = "Glowpane.Open";
pub const SETUP: &str = "Glowpane.Setup";

// Tests use their own names, so they never close or open the real Glowpane.
fn full(name: &str) -> HSTRING {
    match crate::system::test_mode() {
        Some(test) => format!("{name}.Test{}", test.port).into(),
        None => name.into(),
    }
}

pub struct Signal(pub HANDLE);

impl Drop for Signal {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub enum Heard {
    /// We're the only copy, and this goes off when another one calls.
    Listening(Signal),
    /// Another copy was already listening, so it got the signal instead (and shows its window).
    ToldTheOther,
    /// Another copy is open, but it was started as administrator, so we can't reach it.
    NotAllowed,
}

pub fn listen(name: &str) -> Heard {
    unsafe {
        match CreateEventW(None, false, false, &full(name)) {
            Ok(signal) if GetLastError() == ERROR_ALREADY_EXISTS => {
                let signal = Signal(signal);
                let _ = SetEvent(signal.0);
                Heard::ToldTheOther
            }
            Ok(signal) => Heard::Listening(Signal(signal)),
            Err(_) => Heard::NotAllowed,
        }
    }
}

/// Sets off a signal if anyone is listening for it. False if nobody is.
pub fn call(name: &str) -> Result<bool, NotAllowed> {
    unsafe {
        match OpenEventW(EVENT_MODIFY_STATE, false, &full(name)) {
            Ok(signal) => {
                let signal = Signal(signal);
                let _ = SetEvent(signal.0);
                Ok(true)
            }
            Err(problem) if problem.code() == ERROR_ACCESS_DENIED.to_hresult() => Err(NotAllowed),
            Err(_) => Ok(false),
        }
    }
}

/// True if someone is listening, without setting it off.
pub fn is_heard(name: &str) -> bool {
    unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &full(name)).map(Signal).is_ok() }
}

#[derive(Debug)]
pub struct NotAllowed;
