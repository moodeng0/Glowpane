//! Puts Glowpane on this PC, and takes it off again. The installer and the app are the same file: a downloaded
//! copy shows the installer, and the installed copy runs the app.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface};

use super::{Problem, Work, signals};
use crate::settings;
use crate::system::{self, registry};

pub const REMOVE_ARGUMENT: &str = "--uninstall";
pub const NO_WINDOW: u32 = 0x0800_0000;

// Windows shows everything listed here under Settings > Apps.
const APPS_LIST_ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Glowpane";

// Your own user folder, so Glowpane itself doesn't need administrator permission.
fn folder() -> PathBuf {
    system::folder(&system::LOCAL).join("Programs").join("Glowpane")
}

pub fn app_path() -> PathBuf {
    folder().join("Glowpane.exe")
}

fn start_menu_shortcut() -> PathBuf {
    system::folder(&system::START_MENU).join("Glowpane.lnk")
}

fn desktop_shortcut() -> PathBuf {
    system::folder(&system::DESKTOP).join("Glowpane.lnk")
}

pub fn app_size() -> u64 {
    fs::metadata(system::this_program()).map_or(0, |file| file.len())
}

pub fn is_installed() -> bool {
    app_path().exists()
}

pub fn has_desktop_shortcut() -> bool {
    desktop_shortcut().exists()
}

pub fn installed_version() -> Option<String> {
    registry::read_text(APPS_LIST_ENTRY, "DisplayVersion")
}

/// True for a finished copy that isn't the installed one, such as a download. While you're building Glowpane
/// ("cargo run"), it just runs as the app.
pub fn is_setup_copy() -> bool {
    let here = system::this_program().to_string_lossy().to_lowercase();
    if system::test_mode().is_some() {
        return here.contains("setup"); // so tests can pick
    }
    !cfg!(debug_assertions) && here != app_path().to_string_lossy().to_lowercase()
}

// ---- Installing ----

pub fn install(start_with_windows: bool, on_desktop: bool, work: &Work) -> Result<(), Problem> {
    (work.report)("Copying Glowpane…", 0.0);
    close_running_copy()?;
    fs::create_dir_all(folder())?;

    // Copy to a spare name first, so stopping halfway never leaves a broken app behind.
    let (app, spare) = (app_path(), folder().join("Glowpane.exe.new"));
    let copied = copy(&system::this_program(), &spare, work).and_then(|_| {
        // The file stays locked for a moment after the app closes.
        let mut tries = 1;
        loop {
            match fs::rename(&spare, &app) {
                Ok(()) => return Ok(()),
                Err(problem) if tries >= 20 => return Err(problem.into()),
                Err(_) => tries += 1,
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    });
    if copied.is_err() {
        let _ = fs::remove_file(&spare);
    }
    copied?;

    make_shortcut(&start_menu_shortcut())?;
    if on_desktop {
        make_shortcut(&desktop_shortcut())?;
    } else {
        delete(&desktop_shortcut())?;
    }
    settings::set_starts_with_windows(start_with_windows, &app);
    add_to_apps_list(&app)?;
    Ok(())
}

fn copy(from: &Path, to: &Path, work: &Work) -> Result<(), Problem> {
    let (mut from, mut to) = (File::open(from)?, File::create(to)?);
    let (total, mut copied) = (from.metadata()?.len().max(1), 0);
    let mut piece = vec![0; 256 * 1024];
    loop {
        work.check()?;
        let count = from.read(&mut piece)?;
        if count == 0 {
            return Ok(());
        }
        to.write_all(&piece[..count])?;
        copied += count as u64;
        (work.report)("Copying Glowpane…", copied as f64 / total as f64);
    }
}

/// Opens the installed app the way clicking its shortcut would, even if setup is running as administrator.
pub fn open_app() {
    let _ = Command::new("explorer.exe").raw_arg(format!("\"{}\"", app_path().display())).spawn();
}

fn make_shortcut(at: &Path) -> Result<(), Problem> {
    unsafe {
        let started = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let made = (|| {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(app_path().as_path()))?;
            link.SetWorkingDirectory(&HSTRING::from(folder().as_path()))?;
            link.SetDescription(&HSTRING::from("Control your RGB lighting"))?;
            link.cast::<IPersistFile>()?.Save(&HSTRING::from(at), true)
        })();
        if started {
            CoUninitialize();
        }
        Ok(made?)
    }
}

fn add_to_apps_list(app: &Path) -> Result<(), Problem> {
    let write = |name: &str, value: &str| registry::write_text(APPS_LIST_ENTRY, name, value);
    let app_text = app.display().to_string();
    write("DisplayName", "Glowpane")?;
    write("DisplayVersion", system::VERSION)?;
    write("DisplayIcon", &app_text)?;
    write("Publisher", "Glowpane")?;
    write("InstallLocation", &folder().display().to_string())?;
    write("UninstallString", &format!("\"{app_text}\" {REMOVE_ARGUMENT}"))?;
    registry::write_number(APPS_LIST_ENTRY, "EstimatedSize", (fs::metadata(app)?.len() / 1024) as u32)?; // in KB
    registry::write_number(APPS_LIST_ENTRY, "NoModify", 1)?;
    registry::write_number(APPS_LIST_ENTRY, "NoRepair", 1)?;
    Ok(())
}

// ---- Removing ----

pub fn remove(also_settings: bool) -> Result<(), Problem> {
    close_running_copy()?;
    settings::set_starts_with_windows(false, &app_path());
    delete(&start_menu_shortcut())?;
    delete(&desktop_shortcut())?;
    if also_settings {
        settings::delete_all()?;
    }
    registry::delete_key(APPS_LIST_ENTRY);
    Ok(())
}

fn delete(file: &Path) -> Result<(), Problem> {
    match fs::remove_file(file) {
        Err(problem) if problem.kind() != std::io::ErrorKind::NotFound => Err(problem.into()),
        _ => Ok(()),
    }
}

/// A program can't delete itself while it's running, so this leaves a small hidden command behind that keeps
/// trying for about 20 seconds. Call it right before closing.
pub fn delete_app_after_closing() {
    let (app, folder) = (app_path(), folder());
    let (app, folder) = (app.display(), folder.display());
    let command = format!(
        "for /l %i in (1,1,20) do (del /f /q \"{app}\" & if exist \"{app}\" (ping -n 2 127.0.0.1 >nul) else (rmdir \"{folder}\" & exit))"
    );
    let _ = Command::new("cmd.exe").raw_arg(format!("/d /c \"{command}\"")).creation_flags(NO_WINDOW).current_dir(std::env::temp_dir()).spawn();
}

// ---- Closing the copy that's running now ----

fn close_running_copy() -> Result<(), Problem> {
    // An error here means it was started as administrator, so we're not allowed to close it.
    if signals::call(signals::CLOSE).is_ok() {
        for _ in 0..40 {
            if !signals::is_heard(signals::OPEN) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    Err(Problem::new("Glowpane is still open. Right-click its icon near the clock, click Exit, then try again."))
}
