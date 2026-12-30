//! Remembers the last messages to and from the devices Glowpane talks to by itself. When something doesn't work
//! on someone else's PC, "Device report" in the settings puts them in a text file they can choose to send.
//! They're only numbers about lights. Nothing you type is in here.

use std::collections::VecDeque;
use std::fmt::Write;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::*;

use super::device::Device;
use super::usb;
use crate::system;

const MOST: usize = 1500;

static NOTES: Mutex<VecDeque<(u64, String)>> = Mutex::new(VecDeque::new());

/// Tenths of a second since the first note.
fn now() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 / 100
}

pub fn note(text: String) {
    let mut notes = NOTES.lock().unwrap_or_else(|broken| broken.into_inner());
    if notes.len() == MOST {
        notes.pop_front();
    }
    notes.push_back((now(), text));
}

/// Lighting apps that may be talking to the same devices.
fn other_apps() -> Vec<String> {
    const NAMES: [&str; 13] =
        ["swarm", "hator", "synchub", "iot_driver", "aula", "sc620", "signalrgb", "icue", "openrgb", "armoury", "lightingservice", "razer", "lghub"];
    let mut found = vec![];
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
        let mut item = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut item).is_ok();
        while more {
            let end = item.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&item.szExeFile[..end]);
            if NAMES.iter().any(|part| name.to_lowercase().contains(part)) && !found.contains(&name) {
                found.push(name);
            }
            more = Process32NextW(list, &mut item).is_ok();
        }
        let _ = CloseHandle(list);
    }
    found
}

pub fn report(devices: &[Arc<Device>]) -> String {
    let mut text = format!("Glowpane {} on Windows build {}\n\n", system::VERSION, system::windows_build());
    let _ = writeln!(text, "Lighting apps that are open: {}\n", other_apps().join(", "));
    let _ = writeln!(text, "Devices in Glowpane:");
    for device in devices {
        let how = if device.direct.is_some() { "Glowpane itself" } else { "OpenRGB" };
        let look = device.look().map(|look| format!("{:?} #{:02X}{:02X}{:02X}", look.effect, look.color.r, look.color.g, look.color.b));
        let _ = writeln!(text, "  {} ({how}): {}", device.name, look.unwrap_or("left alone".into()));
    }
    let _ = writeln!(text, "\nKeyboards, mice and similar that are plugged in:");
    for part in usb::list_parts() {
        let _ = writeln!(text, "  {part}");
    }
    let _ = writeln!(text, "\nLast messages (now is {:.1} seconds):", now() as f64 / 10.0);
    for (time, line) in NOTES.lock().unwrap_or_else(|broken| broken.into_inner()).iter() {
        let _ = writeln!(text, "{:8.1}  {line}", *time as f64 / 10.0);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_has_the_newest_messages_and_no_addresses() {
        for number in 0..MOST + 5 {
            note(format!("message {number}"));
        }
        let text = report(&[]);
        assert!(text.contains(&format!("message {}\n", MOST + 4)) && !text.contains("message 0\n"));
        assert!(!text.contains(r"\\?\"), "an address can have a serial number in it");
    }
}
