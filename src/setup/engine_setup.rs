//! Gets OpenRGB, the free program that talks to the lights, onto a PC that doesn't have it yet. It comes
//! straight from its official download page, so Glowpane doesn't carry a copy.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering::Relaxed;

use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::core::{HSTRING, PCWSTR, w};

use super::installer::NO_WINDOW;
use super::{Problem, Work};
use crate::system;

struct Part {
    name: &'static str,
    file_name: &'static str,
    size: u64,
    sha256: &'static str,
    host: &'static str,
    path: &'static str,
}

// OpenRGB can't start without this, and its own installer doesn't include it.
const RUNTIME: Part = Part {
    name: "the Microsoft C++ runtime",
    file_name: "vc_redist.x64.exe",
    size: 18_863_624,
    sha256: "9c02c9ed120f671b900e6b9471d890e3b2414117a7e53f4ae2e855466fa2b7c9",
    host: "download.visualstudio.microsoft.com",
    path: "/download/pr/78d061c5-9ef3-42ab-98ed-3309d1095dc4/9C02C9ED120F671B900E6B9471D890E3B2414117A7E53F4AE2E855466FA2B7C9/VC_redist.x64.exe",
};

const OPEN_RGB: Part = Part {
    name: "OpenRGB",
    file_name: "OpenRGB.msi",
    size: 23_345_664,
    sha256: "a4ce48a5e1532750ad4f5248424d42f7f2c710775cee88db070ccdb63c549caa",
    host: "github.com",
    path: "/CalcProgrammer1/OpenRGB/releases/download/release_1.1/OpenRGB_1.1_Windows_64_8e16de2.msi",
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

fn missing() -> Vec<&'static Part> {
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
    fs::create_dir_all(&folder)?;
    let result = download_and_install(&parts, &folder, work);
    let _ = fs::remove_dir_all(&folder); // if this fails, Windows clears it later
    result
}

fn download_and_install(parts: &[&Part], folder: &Path, work: &Work) -> Result<(), Problem> {
    let total: u64 = parts.iter().map(|part| part.size).sum();
    let mut before = 0;
    for part in parts {
        let path = folder.join(part.file_name);
        let label = format!("Downloading {}…", part.name);
        let report = |got: u64| (work.report)(&label, 0.9 * (before + got) as f64 / total as f64);
        download(part, &path, report, work).map_err(|problem| match problem {
            Trouble::Internet => Problem::new(format!("Couldn't download {}. Check your internet connection and try again.", part.name)),
            Trouble::Other(problem) => problem,
        })?;
        if !is_genuine(&mut File::open(&path)?, part)? {
            return Err(Problem::new(format!("The download of {} was damaged. Try again.", part.name)));
        }
        before += part.size;
    }
    work.check()?;
    (work.report)("Setting up OpenRGB. Click Yes if Windows asks.", 0.9);
    run_as_admin(folder)?;
    if is_needed() { Err(Problem::new("OpenRGB didn't install. Try again in a minute.")) } else { Ok(()) }
}

enum Trouble {
    Internet,
    Other(Problem),
}

impl From<windows::core::Error> for Trouble {
    fn from(_: windows::core::Error) -> Trouble {
        Trouble::Internet
    }
}

impl From<io::Error> for Trouble {
    fn from(problem: io::Error) -> Trouble {
        Trouble::Other(problem.into())
    }
}

// Closes a web connection by itself when we're done with it.
struct Web(*mut core::ffi::c_void);

impl Web {
    fn new(handle: *mut core::ffi::c_void) -> Result<Web, Trouble> {
        if handle.is_null() { Err(Trouble::Internet) } else { Ok(Web(handle)) }
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn download(part: &Part, to: &Path, report: impl Fn(u64), work: &Work) -> Result<(), Trouble> {
    unsafe {
        let session = Web::new(WinHttpOpen(w!("Glowpane"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 30_000, 30_000, 30_000, 30_000)?; // give up if nothing at all arrives for 30 seconds
        let connection = Web::new(WinHttpConnect(session.0, &HSTRING::from(part.host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let request = Web::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(part.path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;

        let (mut status, mut size) = (0u32, 4u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(request.0, what, PCWSTR::null(), Some((&raw mut status).cast()), &mut size, std::ptr::null_mut())?;
        if status != 200 {
            return Err(Trouble::Internet);
        }

        let mut file = File::create(to)?;
        let mut piece = vec![0u8; 64 * 1024];
        let mut got = 0;
        loop {
            if work.cancel.load(Relaxed) {
                return Err(Trouble::Other(Problem::Cancelled));
            }
            let mut count = 0;
            WinHttpReadData(request.0, piece.as_mut_ptr().cast(), piece.len() as u32, &mut count)?;
            if count == 0 {
                return Ok(());
            }
            file.write_all(&piece[..count as usize])?;
            got += count as u64;
            if got > part.size {
                return Ok(()); // bigger than it should be, so the check afterwards will turn it down
            }
            report(got);
        }
    }
}

fn is_genuine(file: &mut File, part: &Part) -> io::Result<bool> {
    let mut data = Vec::with_capacity(part.size as usize + 1);
    file.read_to_end(&mut data)?;
    Ok(sha256(&data) == part.sha256)
}

fn sha256(data: &[u8]) -> String {
    let mut hash = [0; 32];
    let result = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) };
    if result.is_err() {
        return String::new(); // never matches
    }
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

// ---- The part that needs administrator permission. It runs in a second, windowless copy of Glowpane. ----

pub const ADMIN_ARGUMENT: &str = "--install-engine";
const FAILED: i32 = -1;
const NOT_GENUINE: i32 = -2;

fn run_as_admin(folder: &Path) -> Result<(), Problem> {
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
            return Err(if problem.code() == ERROR_CANCELLED.to_hresult() {
                Problem::new("OpenRGB needs your permission to install. Try again and click Yes.")
            } else {
                problem.into()
            });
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
    fn hashes_match_the_known_answer() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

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
    fn both_downloads_still_exist_and_are_genuine() {
        let work = Work { report: std::sync::Arc::new(|_, _| {}), cancel: Default::default() };
        for part in [&RUNTIME, &OPEN_RGB] {
            let to = std::env::temp_dir().join(format!("glowpane-test-{}", part.file_name));
            assert!(download(part, &to, |_| {}, &work).is_ok(), "{}", part.name);
            assert!(is_genuine(&mut File::open(&to).unwrap(), part).unwrap(), "{}", part.name);
            fs::remove_file(to).unwrap();
        }
    }
}
