//! Gets OpenRGB, the free program that talks to the lights, onto a PC that doesn't have it yet. It comes
//! straight from its official download page, so Glowpane doesn't carry a copy.

use std::fs::{self, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::core::{HSTRING, PCWSTR, w};

use super::web::{self, Part, is_genuine};
use super::{Doing, Problem, Work};
use crate::system;

// OpenRGB can't start without this, and its own installer doesn't include it.
const RUNTIME: Part = Part {
    name: "the Microsoft C++ runtime",
    file_name: "vc_redist.x64.exe",
    size: 18_863_624,
    sha256: "9c02c9ed120f671b900e6b9471d890e3b2414117a7e53f4ae2e855466fa2b7c9",
    sources: &[(
        "download.visualstudio.microsoft.com",
        "/download/pr/78d061c5-9ef3-42ab-98ed-3309d1095dc4/9C02C9ED120F671B900E6B9471D890E3B2414117A7E53F4AE2E855466FA2B7C9/VC_redist.x64.exe",
    )],
};

const OPEN_RGB: Part = Part {
    name: "OpenRGB",
    file_name: "OpenRGB.msi",
    size: 23_345_664,
    sha256: "a4ce48a5e1532750ad4f5248424d42f7f2c710775cee88db070ccdb63c549caa",
    sources: &[
        ("github.com", "/CalcProgrammer1/OpenRGB/releases/download/release_1.1/OpenRGB_1.1_Windows_64_8e16de2.msi"),
        ("codeberg.org", "/OpenRGB/OpenRGB/releases/download/release_1.1/OpenRGB_1.1_Windows_64_8e16de2.msi"),
    ],
};

// Every OpenRGB check that reaches into RAM or the motherboard's internal wiring. Some DDR5 memory has been
// damaged this way (OpenRGB issue #4934), so on a new install they all start switched off.
const RISKY_CHECKS: [&str; 16] = [
    "Corsair DRAM",
    "Corsair Vengeance RGB DRAM",
    "Crucial Ballistix",
    "ENE SMBus DRAM",
    "Gigabyte RGB Fusion 2 DRAM",
    "HyperX DRAM",
    "Kingston Fury DDR4 DRAM",
    "Kingston Fury DDR5 DRAM",
    "Patriot Viper",
    "Patriot Viper Steel",
    "T-Force Xtreem DDR4 DRAM",
    "ASRock Motherboard SMBus Controllers",
    "ASUS Aura SMBus Motherboard",
    "EVGA Motherboard SMBus Controllers",
    "Gigabyte RGB Fusion",
    "Gigabyte RGB Fusion 2 SMBus",
];

fn folder() -> PathBuf {
    system::folder(&system::PROGRAM_FILES).join("OpenRGB")
}

/// Where OpenRGB is, or `None` if it isn't installed.
pub fn open_rgb_path() -> Option<PathBuf> {
    Some(folder().join("OpenRGB.exe")).filter(|path| path.exists())
}

pub fn is_needed() -> bool {
    open_rgb_path().is_none()
}

fn missing() -> Vec<&'static Part<'static>> {
    let windows = system::folder(&system::SYSTEM);
    let has_runtime =
        ["msvcp140.dll", "msvcp140_codecvt_ids.dll", "vcruntime140.dll", "vcruntime140_1.dll"].iter().all(|file| windows.join(file).exists());
    match (is_needed(), has_runtime) {
        (false, _) => vec![],
        (true, true) => vec![&OPEN_RGB],
        (true, false) => vec![&RUNTIME, &OPEN_RGB],
    }
}

pub fn download_size() -> u64 {
    missing().iter().map(|part| part.size).sum()
}

/// Downloads what's missing, then asks Windows for permission to install it.
pub fn install(work: &Work) -> Result<(), Problem> {
    let parts = missing();
    if parts.is_empty() {
        return Ok(());
    }
    let folder = std::env::temp_dir().join(format!("Glowpane-{}", std::process::id()));
    fs::create_dir_all(&folder).or_say("Couldn't save the download")?;
    let result = download_and_install(&parts, &folder, work);
    let _ = fs::remove_dir_all(&folder); // if this fails, Windows clears it later
    result
}

fn download_and_install(parts: &[&Part], folder: &Path, work: &Work) -> Result<(), Problem> {
    let total: u64 = parts.iter().map(|part| part.size).sum();
    let mut before = 0;
    for part in parts {
        let path = folder.join(part.file_name);
        let share = part.size as f64 / total as f64;
        web::get(part, &path, &work.part(0.9 * before as f64 / total as f64, 0.9 * share)).map_err(|problem| problem.with("Glowpane is installed, but OpenRGB isn't."))?;
        before += part.size;
    }
    work.check()?;
    (work.report)("Setting up OpenRGB. Click Yes if Windows asks.", 0.9);
    run_as_admin(folder)?;
    if is_needed() { Err(Problem::new("OpenRGB didn't install. Try again in a minute.")) } else { Ok(()) }
}

// ---- The part that needs administrator permission. It runs in a second, windowless copy of Glowpane. ----

pub const ADMIN_ARGUMENT: &str = "--install-engine";
const NO_WINDOW: u32 = 0x0800_0000;
const FAILED: i32 = -1;
const NOT_GENUINE: i32 = -2;

fn run_as_admin(folder: &Path) -> Result<(), Problem> {
    if system::test_mode().is_some() {
        let pretend = self::folder();
        return fs::create_dir_all(&pretend).and_then(|_| fs::copy(folder.join(OPEN_RGB.file_name), pretend.join("OpenRGB.exe"))).map(|_| ()).or_say("Couldn't pretend");
    }
    let program = HSTRING::from(system::this_program().as_path());
    let words = HSTRING::from(format!("{ADMIN_ARGUMENT} \"{}\"", folder.display()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(words.as_ptr()),
        ..Default::default()
    };
    let mut code = 0;
    unsafe {
        if let Err(problem) = ShellExecuteExW(&mut info) {
            if problem.code() == ERROR_CANCELLED.to_hresult() {
                return Err(Problem::new("OpenRGB needs your permission to install. Try again and click Yes."));
            }
            return Err(problem).or_say("Couldn't start setting up OpenRGB");
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
    }
    match code as i32 {
        0 => Ok(()),
        1618 => Err(Problem::new("Windows is busy installing something else. Wait a minute, then try again.")),
        code => Err(Problem::new(format!("OpenRGB didn't install (code {code}). Restart your PC and try again."))),
    }
}

/// Installs the downloaded files. Returns 0 if everything went well.
pub fn install_as_admin(folder: &Path) -> i32 {
    [&RUNTIME, &OPEN_RGB].into_iter().map(|part| install_part(part, &folder.join(part.file_name)).unwrap_or(FAILED)).find(|code| *code != 0).unwrap_or(0)
}

fn install_part(part: &Part, path: &Path) -> io::Result<i32> {
    if !path.exists() {
        return Ok(0);
    }
    // Holding the file open means nobody can swap it between the check and the install.
    const OTHERS_MAY_READ: u32 = 1;
    let mut held = OpenOptions::new().read(true).share_mode(OTHERS_MAY_READ).open(path)?;
    if !is_genuine(&mut held, part)? {
        return Ok(NOT_GENUINE);
    }

    let mut command;
    if part.file_name == RUNTIME.file_name {
        command = Command::new(path);
        command.args(["/install", "/quiet", "/norestart"]);
    } else {
        switch_off_risky_checks()?;
        command = Command::new(system::folder(&system::SYSTEM).join("msiexec.exe"));
        command.raw_arg(format!("/i \"{}\" ADDLOCAL=ALL /qn /norestart", path.display()));
    }
    let code = command.creation_flags(NO_WINDOW).status()?.code().unwrap_or(FAILED);
    Ok(match code {
        3010 => 0,                                                 // fine, but wants a restart at some point
        1638 if part.file_name == RUNTIME.file_name => 0,          // a newer one is already there
        code => code,
    })
}

// OpenRGB starts looking for devices the moment it's installed, so this has to be there first.
fn switch_off_risky_checks() -> io::Result<()> {
    let settings = folder().join("service_config");
    let file = settings.join("OpenRGB.json");
    if file.exists() {
        return Ok(());
    }
    fs::create_dir_all(settings)?;
    fs::write(file, risky_checks_off())
}

fn risky_checks_off() -> String {
    let checks: serde_json::Map<_, _> = RISKY_CHECKS.iter().map(|name| (name.to_string(), false.into())).collect();
    serde_json::json!({ "Detectors": { "detectors": checks } }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_risky_check_is_off() {
        let file: serde_json::Value = serde_json::from_str(&risky_checks_off()).unwrap();
        let checks = file["Detectors"]["detectors"].as_object().unwrap();
        assert_eq!(checks.len(), 16);
        assert!(checks.values().all(|on| *on == false));
    }

    // Uses the internet, so it only runs when asked: cargo test -- --ignored
    #[test]
    #[ignore]
    fn every_download_still_exists_and_is_genuine() {
        let work = Work { report: std::sync::Arc::new(|_, _| {}), cancel: Default::default() };
        for part in [&RUNTIME, &OPEN_RGB] {
            for source in part.sources {
                let to = std::env::temp_dir().join(format!("glowpane-test-{}-{}", source.0, part.file_name));
                let only = Part { sources: &[*source], ..*part };
                assert_eq!(web::get(&only, &to, &work), Ok(()), "{}", source.0);
                fs::remove_file(to).unwrap();
            }
        }
    }
}
