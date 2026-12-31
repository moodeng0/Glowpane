//! Looks on GitHub for a newer Glowpane, and puts it in place if you want it. This only asks which version is the
//! newest. Nothing about you, your PC or your devices is sent.

use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

use serde::Deserialize;
use windows::Win32::UI::Shell::{QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, SHQueryUserNotificationState};

use super::web::{self, Part, Reason};
use super::{Doing, Problem, Work, installer};
use crate::system;

const LIST: web::Source = ("api.github.com", "/repos/moodeng0/Glowpane/releases/latest");
const DOWNLOADS: &str = "/moodeng0/Glowpane/releases/download";
const FILE: &str = "GlowpaneSetup.exe";

/// A version that's newer than this one.
#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub version: String,
    size: u64,
    sha256: String,
}

/// The page that says what's new in a version.
pub fn page_about(version: &str) -> String {
    format!("https://github.com/moodeng0/Glowpane/releases/tag/{version}")
}

// ---- Looking ----

/// Looks for a new version now and then, on its own thread.
pub struct Lookout(Sender<bool>);

impl Lookout {
    pub fn start(mut is_on: bool, tell: impl Fn(Update) + Send + 'static) -> Lookout {
        const FIRST: Duration = Duration::from_secs(20); // the lights go first
        const USUAL: Duration = Duration::from_secs(6 * 60 * 60);
        const AFTER_A_PROBLEM: Duration = Duration::from_secs(15 * 60);
        const WHILE_BUSY: Duration = Duration::from_secs(60);

        let (sender, inbox) = channel();
        std::thread::spawn(move || {
            let mut wait = if system::test_mode().is_some() { Duration::from_millis(500) } else { FIRST };
            loop {
                match inbox.recv_timeout(wait) {
                    Ok(on) => {
                        // Switching it on looks right away.
                        wait = if on && !is_on { Duration::ZERO } else { USUAL };
                        is_on = on;
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => {}
                }
                installer::clear_leftovers(); // the version before this one, if it was still closing earlier
                wait = if !is_on {
                    USUAL
                } else if is_busy() {
                    WHILE_BUSY
                } else {
                    match look() {
                        Ok(found) => {
                            found.into_iter().for_each(&tell);
                            USUAL
                        }
                        Err(_) => AFTER_A_PROBLEM,
                    }
                };
            }
        });
        Lookout(sender)
    }

    pub fn set_on(&self, on: bool) {
        let _ = self.0.send(on);
    }
}

/// True while a game or a video fills the screen, during a presentation, and while the PC is locked.
fn is_busy() -> bool {
    let state = unsafe { SHQueryUserNotificationState() };
    system::test_mode().is_none() && state.is_ok_and(|state| state != QUNS_ACCEPTS_NOTIFICATIONS && state != QUNS_APP)
}

fn look() -> Result<Option<Update>, Reason> {
    let answer = match system::test_mode() {
        Some(test) => std::fs::read(test.folder.join("Update").join("latest.json")).map_err(|problem| system::explain(&problem))?,
        None => web::page(LIST)?,
    };
    Ok(newer(&answer, system::VERSION))
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    /// The file's fingerprint, worked out by GitHub when it was uploaded.
    digest: Option<String>,
}

// Only says yes to a version that's newer, finished and complete.
fn newer(answer: &[u8], now: &str) -> Option<Update> {
    let release: Release = serde_json::from_slice(answer).ok()?;
    let is_newer = numbers(&release.tag_name)? > numbers(now)?;
    if !is_newer || release.draft || release.prerelease {
        return None;
    }
    let setup = release.assets.into_iter().find(|asset| asset.name == FILE)?;
    let sha256 = setup.digest?.strip_prefix("sha256:")?.to_lowercase();
    let is_whole = sha256.len() == 64 && (1..100_000_000).contains(&setup.size);
    is_whole.then_some(Update { version: release.tag_name, size: setup.size, sha256 })
}

// "0.10.2" becomes [0, 10, 2]. Anything that isn't three plain numbers is turned down.
fn numbers(version: &str) -> Option<[u32; 3]> {
    if !version.bytes().all(|letter| letter.is_ascii_digit() || letter == b'.') {
        return None;
    }
    version.split('.').map(|part| part.parse().ok()).collect::<Option<Vec<u32>>>()?.try_into().ok()
}

// ---- Updating ----

/// Downloads the new version, checks it, and starts it in place of this one. If it all works, the new one closes this
/// one, so this only comes back with bad news.
pub fn install(update: &Update, is_hidden: bool, work: &Work) -> Problem {
    let result = (|| {
        let new = installer::spare_path();
        if let Some(test) = system::test_mode() {
            std::fs::copy(test.folder.join("Update").join(FILE), &new).or_say("Couldn't pretend to download")?;
        } else {
            let path = format!("{DOWNLOADS}/{}/{FILE}", update.version);
            let name = format!("Glowpane {}", update.version);
            web::get(&Part { name: &name, file_name: FILE, size: update.size, sha256: &update.sha256, sources: &[("github.com", &path)] }, &new, work)?;
        }
        installer::switch_to(&new, is_hidden)
    })();
    match result {
        Err(problem) => problem,
        Ok(never) => match never {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "71909d4dc7ba218fb50b700b23cf5cf825a095a623b57a52cdf6670dc9387df8";

    fn answer(tag: &str, more: &str, digest: &str) -> String {
        format!(
            r#"{{ "tag_name": "{tag}", "body": "words", {more} "assets": [
                {{ "name": "Other.zip", "size": 5, "digest": null }},
                {{ "name": "GlowpaneSetup.exe", "size": 1498624, "digest": {digest}, "state": "uploaded" }} ] }}"#
        )
    }

    #[test]
    fn only_a_newer_version_counts() {
        let digest = format!(r#""sha256:{HASH}""#);
        let found = |tag: &str, now: &str| newer(answer(tag, "", &digest).as_bytes(), now).map(|update| update.version);
        assert_eq!(found("0.9.1", "0.9.0").as_deref(), Some("0.9.1"));
        assert_eq!(found("0.10.0", "0.9.9").as_deref(), Some("0.10.0"));
        assert_eq!(found("1.0.0", "0.10.3").as_deref(), Some("1.0.0"));
        for (tag, now) in [("0.9.0", "0.9.0"), ("0.8.1", "0.9.0"), ("0.9.9", "0.10.0")] {
            assert_eq!(found(tag, now), None, "{tag} {now}");
        }
    }

    #[test]
    fn anything_odd_is_turned_down() {
        let digest = format!(r#""sha256:{HASH}""#);
        for tag in ["v0.9.1", "0.9", "0.9.1.2", "0.9.1-test", "0.9.1/../../someone/else", "", "0.9.+1", "99999999999.0.0"] {
            assert_eq!(newer(answer(tag, "", &digest).as_bytes(), "0.9.0"), None, "{tag}");
        }
        assert_eq!(newer(answer("0.9.1", r#""draft": true,"#, &digest).as_bytes(), "0.9.0"), None);
        assert_eq!(newer(answer("0.9.1", r#""prerelease": true,"#, &digest).as_bytes(), "0.9.0"), None);
        for no_digest in ["null", r#""""#, r#""sha256:abc""#, r#""md5:71909d4dc7ba218fb50b700b23cf5cf8""#] {
            assert_eq!(newer(answer("0.9.1", "", no_digest).as_bytes(), "0.9.0"), None, "{no_digest}");
        }
        assert_eq!(newer(b"<html>not a list</html>", "0.9.0"), None);
        assert_eq!(newer(br#"{ "tag_name": "0.9.1", "assets": [] }"#, "0.9.0"), None);
    }

    // Uses the internet, so it only runs when asked: cargo test -- --ignored
    #[test]
    #[ignore]
    fn the_latest_release_can_be_found_downloaded_and_checked() {
        let update = newer(&web::page(LIST).unwrap(), "0.0.1").expect("a release with a fingerprint");
        let path = format!("{DOWNLOADS}/{}/{FILE}", update.version);
        let to = std::env::temp_dir().join("glowpane-test-update.exe");
        let work = Work { report: std::sync::Arc::new(|_, _| {}), cancel: Default::default() };
        let part = Part { name: "Glowpane", file_name: FILE, size: update.size, sha256: &update.sha256, sources: &[("github.com", &path)] };
        assert_eq!(web::get(&part, &to, &work), Ok(()));
        assert_eq!(std::fs::metadata(&to).unwrap().len(), update.size);
        std::fs::remove_file(&to).unwrap();
        // The same file with another fingerprint is thrown away.
        let other = Part { sha256: &HASH.replace('7', "0"), ..part };
        assert_eq!(web::get(&other, &to, &work), Err(Problem::new("The download of Glowpane was damaged. Try again.")));
        assert!(!to.exists());
    }
}
