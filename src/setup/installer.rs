//! Puts Glowpane on this PC, and takes it off again. The installer and the app are the same file: a downloaded
//! copy shows the installer, and the installed copy runs the app.

use std::convert::Infallible;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface};

use super::{Doing, Problem, Work, signals};
use crate::settings;
use crate::system::{self, registry};

pub const REMOVE_ARGUMENT: &str = "--uninstall";
/// Passed to a new version when it takes the place of an old one.
pub const UPDATED_ARGUMENT: &str = "--updated";
pub const HIDDEN_ARGUMENT: &str = "--hidden";

// Windows shows everything listed here under Settings > Apps.
const APPS_LIST_ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Glowpane";

// Your own user folder, so Glowpane itself doesn't need administrator permission.
fn folder() -> PathBuf {
    system::folder(&system::LOCAL).join("Programs").join("Glowpane")
}

pub fn app_path() -> PathBuf {
    folder().join("Glowpane.exe")
}

/// Where a new version waits before it takes the place of the old one.
pub fn spare_path() -> PathBuf {
    folder().join("Glowpane.exe.new")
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

/// Only the installed copy can update itself.
pub fn is_installed_copy() -> bool {
    system::this_program().to_string_lossy().to_lowercase() == app_path().to_string_lossy().to_lowercase()
}

/// True for a finished copy that isn't the installed one, such as a download. While you're building Glowpane
/// ("cargo run"), it just runs as the app.
pub fn is_setup_copy() -> bool {
    if system::test_mode().is_some() {
        return system::this_program().to_string_lossy().to_lowercase().contains("setup"); // so tests can pick
    }
    !cfg!(debug_assertions) && !is_installed_copy()
}

// ---- Installing ----

pub fn install(start_with_windows: bool, on_desktop: bool, work: &Work) -> Result<(), Problem> {
    (work.report)("Copying Glowpane…", 0.0);
    clear_leftovers();
    close_running_copy()?;
    fs::create_dir_all(folder()).or_say("Couldn't make a folder for Glowpane")?;

    // Copy to a spare name first, so stopping halfway never leaves a broken app behind.
    let (app, spare) = (app_path(), spare_path());
    let copied = copy(&system::this_program(), &spare, work).and_then(|_| replace(&app, &spare).or_say("Couldn't put the new Glowpane in place"));
    if copied.is_err() {
        let _ = fs::remove_file(&spare);
    }
    copied?;
    (work.report)("Adding Glowpane to Windows…", 1.0);

    // Some antivirus apps hold this up until you answer a question.
    const PATIENCE: Duration = Duration::from_secs(20);
    const STUCK: &str = "Glowpane is installed, but adding it to the Start menu got stuck. An antivirus app may be waiting for an answer.";
    work.try_for(PATIENCE, move || add_to_windows(&app, start_with_windows, on_desktop))?.unwrap_or_else(|| Err(Problem::new(STUCK)))
}

// Glowpane works without any of these, so it tries all of them even if one fails.
fn add_to_windows(app: &Path, start_with_windows: bool, on_desktop: bool) -> Result<(), Problem> {
    settings::set_starts_with_windows(start_with_windows, app);
    let listed = add_to_apps_list(app).or_say("Glowpane is installed, but it couldn't be added to the list of apps in Windows");
    let desktop = if on_desktop { make_shortcut(&desktop_shortcut()) } else { delete(&desktop_shortcut()) };
    let desktop = desktop.or_say("Glowpane is installed, but its desktop shortcut couldn't be changed");
    let menu = make_shortcut(&start_menu_shortcut()).or_say("Glowpane is installed, but it couldn't be added to the Start menu");
    listed.and(desktop).and(menu)
}

fn copy(from: &Path, to: &Path, work: &Work) -> Result<(), Problem> {
    const FAILED: &str = "Couldn't save Glowpane on this PC";
    let mut from = File::open(from).or_say("Couldn't read the setup file")?;
    let mut to = File::create(to).or_say(FAILED)?;
    let (total, mut copied) = (app_size().max(1), 0);
    let mut piece = vec![0; 256 * 1024];
    loop {
        work.check()?;
        let count = from.read(&mut piece).or_say("Couldn't read the setup file")?;
        if count == 0 {
            return Ok(());
        }
        to.write_all(&piece[..count]).or_say(FAILED)?;
        copied += count as u64;
        (work.report)("Copying Glowpane…", copied as f64 / total as f64);
    }
}

// Puts the new copy where the old one is.
fn replace(app: &Path, new: &Path) -> io::Result<()> {
    // The file stays locked for a moment after the app closes.
    for _ in 0..8 {
        if fs::rename(new, app).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    fs::metadata(new)?; // if something took the new one away, keep the old one
    // Windows never replaces a program that's still running, such as a copy that got stuck while closing. But it
    // does let us move it out of the way.
    let old = move_away(app)?;
    fs::rename(new, app).inspect_err(|_| {
        let _ = fs::rename(&old, app);
    })
}

/// Where old copies go when they can't be deleted yet.
fn leftovers() -> PathBuf {
    system::folder(&system::LOCAL).join("Temp").join("Glowpane")
}

fn move_away(app: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(leftovers())?;
    let free = (1..).map(|number| leftovers().join(format!("Old Glowpane {number}.exe"))).find(|path| !path.exists());
    let old = free.unwrap_or_default();
    fs::rename(app, &old)?;
    Ok(old)
}

/// Deletes old copies that aren't running anymore.
pub fn clear_leftovers() {
    let _ = fs::remove_dir_all(leftovers());
}

/// Opens the installed app the way clicking its shortcut would, even if setup is running as administrator.
pub fn open_app() {
    let _ = Command::new("explorer.exe").raw_arg(format!("\"{}\"", app_path().display())).spawn();
}

// ---- Updating from inside the app ----

/// Puts a new version where this one is and starts it. Windows lets a program move while it's running, so this one
/// carries on until the new one has started and closes it. If that doesn't happen, everything goes back to how it was.
pub fn switch_to(new: &Path, is_hidden: bool) -> Result<Infallible, Problem> {
    const FAILED: &str = "Couldn't put the new version in place";
    const NOT_STARTED: &str = "The new version didn't start, so you still have the one you had.";
    let app = app_path();
    let old = move_away(&app).or_say(FAILED)?;
    let go_back = |problem| {
        let _ = fs::remove_file(&app);
        let _ = fs::rename(&old, &app);
        problem
    };
    fs::rename(new, &app).or_say(FAILED).map_err(go_back)?;

    let mut words = vec![UPDATED_ARGUMENT];
    if is_hidden {
        words.push(HIDDEN_ARGUMENT);
    }
    let mut started = Command::new(&app).args(words).spawn().map_err(|_| go_back(Problem::new(NOT_STARTED)))?;
    for _ in 0..80 {
        if !matches!(started.try_wait(), Ok(None)) {
            break; // it stopped by itself, so something is wrong with it
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let _ = started.kill();
    let _ = started.wait();
    Err(go_back(Problem::new(NOT_STARTED)))
}

/// The first thing a new version does: close the old one and take its place in Windows' list of apps.
pub fn take_over() -> Result<(), Problem> {
    close_running_copy()?;
    if is_installed_copy() {
        let _ = add_to_apps_list(&app_path());
    }
    Ok(())
}

fn make_shortcut(at: &Path) -> io::Result<()> {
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

fn add_to_apps_list(app: &Path) -> io::Result<()> {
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
    clear_leftovers();
    close_running_copy()?;
    // This is the program that's running now. It can't delete itself, but it can move itself to the Temp folder,
    // which Windows cleans up.
    let app = app_path();
    if app.exists() {
        move_away(&app).or_say("Couldn't remove Glowpane")?;
        clear_leftovers();
    }
    let _ = fs::remove_dir(folder()); // stays if there's something of yours in it
    settings::set_starts_with_windows(false, &app);
    for shortcut in [start_menu_shortcut(), desktop_shortcut()] {
        delete(&shortcut).or_say("Couldn't remove a shortcut")?;
    }
    if also_settings {
        settings::delete_all().or_say("Couldn't delete your settings")?;
    }
    registry::delete_key(APPS_LIST_ENTRY);
    Ok(())
}

fn delete(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(problem) if problem.kind() != io::ErrorKind::NotFound => Err(problem),
        _ => Ok(()),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_copy_replaces_a_read_only_one_and_a_missing_one_changes_nothing() {
        let here = std::env::temp_dir().join(format!("glowpane-replace-{}", std::process::id()));
        fs::create_dir_all(&here).unwrap();
        let (app, new) = (here.join("app"), here.join("new"));
        fs::write(&app, "old").unwrap();
        assert!(replace(&app, &new).is_err());
        assert_eq!(fs::read_to_string(&app).unwrap(), "old");

        let mut rights = fs::metadata(&app).unwrap().permissions();
        rights.set_readonly(true);
        fs::set_permissions(&app, rights).unwrap();
        fs::write(&new, "new").unwrap();
        replace(&app, &new).unwrap();
        assert_eq!(fs::read_to_string(&app).unwrap(), "new");
        assert!(!new.exists());
        clear_leftovers();
        assert!(!leftovers().exists(), "the read-only one should be gone too");
        fs::remove_dir_all(here).unwrap();
    }
}
