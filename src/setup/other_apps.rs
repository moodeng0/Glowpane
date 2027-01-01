//! Other lighting apps. Two of them talking to the same device makes it flash or show the wrong colors, so the
//! installer and the main window can close them.

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::time::Duration;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};

use super::engine_setup::NO_WINDOW;
use crate::system;

pub const ADMIN_ARGUMENT: &str = "--close-lighting-apps";

/// What it's called, and its programs without ".exe". Only whole names count, unless there's a * at the end.
type App = (&'static str, &'static [&'static str]);

// Synapse 4 isn't here, because its program also runs Razer's sound settings. Neither are the parts that only look for
// updates.
const APPS: [App; 12] = [
    ("SignalRGB", &["signalrgb", "signalrgblauncher"]),
    ("iCUE", &["icue", "icuelauncher"]),
    ("Razer Synapse", &["razer synapse 3", "razer synapse service process"]),
    ("Logitech G HUB", &["lghub", "lghub_agent", "lghub_system_tray"]),
    ("SteelSeries GG", &["steelseriesgg", "steelseriesggclient", "steelseriesengine", "steelseriesengine3"]),
    ("Roccat Swarm", &["roccat_swarm", "roccat_swarm_monitor", "turtle beach swarm ii"]),
    ("Armoury Crate", &["armourycrate", "armourycrate.usersessionhelper", "lightingservice"]),
    ("Glorious Core", &["glorious core"]),
    ("NGENUITY", &["ngenuity2"]),
    ("Hator's app", &["hator*", "synchub*", "iot_driver*"]),
    ("AULA's app", &["aula*", "sc620*"]),
    ("the mouse's own app", &["oemdrv"]),
];

/// Tests have an app of their own, so they never close a real one.
const PRETEND: [App; 1] = [("Pretend RGB", &["pretend rgb*"])];

fn app_of(program: &str, apps: &[App]) -> Option<&'static str> {
    let program = program.to_lowercase();
    let program = program.strip_suffix(".exe").unwrap_or(&program);
    let is_it = |name: &&str| name.strip_suffix('*').map_or(program == *name, |start| program.starts_with(start));
    apps.iter().find(|(_, programs)| programs.iter().any(|name| is_it(&name))).map(|(app, _)| *app)
}

fn running() -> Vec<(u32, &'static str)> {
    let apps: &[App] = if system::test_mode().is_some() { &PRETEND } else { &APPS };
    system::programs().into_iter().filter_map(|(id, program)| Some((id, app_of(&program, apps)?))).collect()
}

/// The names of the ones that are open now.
pub fn open() -> Vec<&'static str> {
    let mut names: Vec<_> = running().into_iter().map(|(_, app)| app).collect();
    names.sort();
    names.dedup();
    names
}

/// Closes them all. Windows only lets an administrator close some of them, so it may ask you.
pub fn close() {
    stop_all();
    if !running().is_empty() && system::test_mode().is_none() {
        let _ = system::run_as_admin(ADMIN_ARGUMENT); // if you say no, the window says what's still open
    }
}

/// Also what the copy with administrator permission does.
pub fn stop_all() {
    // Windows may start this service again if it's only closed, so ask it to stop first. Without administrator
    // permission nothing happens here.
    if open().contains(&"Armoury Crate") {
        let _ = Command::new(system::folder(&system::SYSTEM).join("sc.exe")).args(["stop", "LightingService"]).creation_flags(NO_WINDOW).status();
    }
    // Some start each other again, so look more than once.
    for _ in 0..4 {
        for (id, _) in running() {
            unsafe {
                if let Ok(program) = OpenProcess(PROCESS_TERMINATE, false, id) {
                    let _ = TerminateProcess(program, 0);
                    let _ = CloseHandle(program);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(400));
        if running().is_empty() {
            return;
        }
    }
}

/// "SignalRGB", "SignalRGB and iCUE", or "SignalRGB, iCUE and Armoury Crate".
pub fn in_words(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => one.to_string(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lighting_apps_count() {
        for (program, app) in [("SignalRgb.exe", "SignalRGB"), ("iCUE.exe", "iCUE"), ("Hator SyncHub.exe", "Hator's app"), ("OemDrv.exe", "the mouse's own app")] {
            assert_eq!(app_of(program, &APPS), Some(app));
        }
        // Ours, OpenRGB, Razer's sound settings and services, and names that only look a bit like one
        for program in ["Glowpane.exe", "GlowpaneSetup.exe", "OpenRGB.exe", "RazerAppEngine.exe", "RZSurroundHelper.exe", "lghub_updater.exe", "SignalRgb.Service.exe", "explorer.exe", "", ".exe"] {
            assert_eq!(app_of(program, &APPS), None, "{program}");
        }
    }

    #[test]
    fn names_read_like_a_sentence() {
        assert_eq!(in_words(&["A"]), "A");
        assert_eq!(in_words(&["A", "B"]), "A and B");
        assert_eq!(in_words(&["A", "B", "C"]), "A, B and C");
    }
}
