//! Small helpers for asking Windows about folders, versions, the registry and other programs.

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_LocalAppData, FOLDERID_ProgramFiles, FOLDERID_Programs, FOLDERID_RoamingAppData, FOLDERID_System, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::GUID;

pub const ROAMING: GUID = FOLDERID_RoamingAppData;
pub const LOCAL: GUID = FOLDERID_LocalAppData;
pub const START_MENU: GUID = FOLDERID_Programs;
pub const DESKTOP: GUID = FOLDERID_Desktop;
pub const PROGRAM_FILES: GUID = FOLDERID_ProgramFiles;
pub const SYSTEM: GUID = FOLDERID_System;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn folder(id: &GUID) -> PathBuf {
    if let Some(test) = test_mode()
        && let Some(name) = [(ROAMING, "Roaming"), (LOCAL, "Local"), (START_MENU, "Start menu"), (DESKTOP, "Desktop")].iter().find(|(own, _)| own == id)
    {
        let folder = test.folder.join(name.1);
        let _ = std::fs::create_dir_all(&folder);
        return folder;
    }
    // Tests can make this folder to act like a PC without OpenRGB.
    if let Some(folder) = test_mode().map(|test| test.folder.join("Program Files")).filter(|folder| *id == PROGRAM_FILES && folder.exists()) {
        return folder;
    }
    unsafe {
        let Ok(path) = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) else { return PathBuf::new() };
        let text = path.to_string().unwrap_or_default();
        CoTaskMemFree(Some(path.0.cast_const().cast()));
        text.into()
    }
}

pub fn this_program() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

/// Which build of Windows this is. Windows 11 starts at 22000.
pub fn windows_build() -> u32 {
    windows::core::link!("ntdll.dll" "system" fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32);
    let mut info = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    unsafe { RtlGetVersion(&mut info) };
    info.dwBuildNumber
}

/// Words for a problem, without the code number Rust adds at the end.
pub fn explain(problem: &std::io::Error) -> String {
    let text = problem.to_string();
    text.split(" (os error").next().unwrap_or(&text).to_string()
}

// ---- Testing ----

/// For trying out changes without touching your real lights, settings or installed copy. Set GLOWPANE_TEST to a
/// port number and a folder, such as 6799;C:\somewhere, and run a pretend OpenRGB on that port. Everything
/// Glowpane would save goes in that folder instead, and in "Software\Glowpane Test" in the registry. After another
/// semicolon come the addresses of pretend Wi-Fi lights, with commas between them.
pub struct TestMode {
    pub port: u16,
    pub folder: PathBuf,
    pub wifi: Vec<Ipv4Addr>,
}

pub fn test_mode() -> Option<&'static TestMode> {
    static MODE: OnceLock<Option<TestMode>> = OnceLock::new();
    MODE.get_or_init(|| {
        let text = std::env::var("GLOWPANE_TEST").ok()?;
        let (port, folder) = text.split_once(';')?;
        let (folder, wifi) = folder.split_once(';').unwrap_or((folder, ""));
        let wifi = wifi.split(',').filter_map(|ip| ip.parse().ok()).collect();
        Some(TestMode { port: port.parse().ok()?, folder: Path::new(folder).to_path_buf(), wifi })
    })
    .as_ref()
}

// ---- The registry, where Windows keeps its own lists. Only your part of it (HKEY_CURRENT_USER). ----

pub mod registry {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::*;
    use windows::core::{HSTRING, Result};

    fn place(key: &str) -> HSTRING {
        match super::test_mode() {
            Some(_) => format!(r"Software\Glowpane Test\{key}").into(),
            None => key.into(),
        }
    }

    pub fn read_text(key: &str, name: &str) -> Option<String> {
        unsafe {
            let (key, name) = (place(key), HSTRING::from(name));
            let mut size = 0;
            if RegGetValueW(HKEY_CURRENT_USER, &key, &name, RRF_RT_REG_SZ, None, None, Some(&mut size)) != ERROR_SUCCESS {
                return None;
            }
            let mut text = vec![0u16; size as usize / 2 + 1];
            size = text.len() as u32 * 2;
            let read = RegGetValueW(HKEY_CURRENT_USER, &key, &name, RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size));
            if read != ERROR_SUCCESS {
                return None;
            }
            let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
            Some(String::from_utf16_lossy(&text[..end]))
        }
    }

    pub fn write_text(key: &str, name: &str, value: &str) -> Result<()> {
        let text: Vec<u16> = value.encode_utf16().chain([0]).collect();
        unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, &place(key), &HSTRING::from(name), REG_SZ.0, Some(text.as_ptr().cast()), text.len() as u32 * 2).ok()
        }
    }

    pub fn write_number(key: &str, name: &str, value: u32) -> Result<()> {
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &place(key), &HSTRING::from(name), REG_DWORD.0, Some((&raw const value).cast()), 4).ok() }
    }

    pub fn delete_value(key: &str, name: &str) {
        unsafe {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &place(key), &HSTRING::from(name));
        }
    }

    pub fn delete_key(key: &str) {
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &place(key));
        }
    }
}
