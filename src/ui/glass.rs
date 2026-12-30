//! Asks Windows 11 to put real blurred glass behind a window.

use std::sync::OnceLock;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute};
use windows::Win32::UI::Controls::MARGINS;

use super::canvas::Color;
use crate::lighting::effects::to_byte;
use crate::settings::Settings;
use crate::system;

const DARK_MODE: i32 = 20;
const CORNER_STYLE: i32 = 33;
const BACKDROP_STYLE: i32 = 38;

// Blurred glass arrived in this version of Windows 11. Older versions get the solid look.
fn is_supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| system::windows_build() >= 22621)
}

fn uses_glass(settings: &Settings) -> bool {
    is_supported() && settings.use_glass
}

pub fn apply(window: HWND, settings: &Settings) {
    let set = |what: i32, value: i32| unsafe {
        let _ = DwmSetWindowAttribute(window, DWMWINDOWATTRIBUTE(what), (&raw const value).cast(), 4);
    };
    let everywhere = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(window, &everywhere);
    }
    set(DARK_MODE, 1);
    set(CORNER_STYLE, 2); // 2 = rounded
    set(BACKDROP_STYLE, if uses_glass(settings) { 3 } else { 1 }); // 3 = strong blur, 1 = none
}

/// The dark layer on top of the glass. More transparency makes it thinner.
pub fn tint(settings: &Settings) -> Color {
    let thickness = if uses_glass(settings) { 0.97 - settings.transparency / 100.0 * 0.52 } else { 1.0 };
    Color::hex(0x131014).alpha(to_byte(thickness))
}
