//! Your choices, saved in %AppData%\Glowpane\settings.json. They never leave this PC.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
use windows::core::BOOL;

use crate::lighting::effects::{Effect, Look, Rgb};
use crate::lighting::scenes::Scene;
use crate::system::{self, registry};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Settings {
    pub start_hidden: bool,
    pub keep_running_when_closed: bool,
    pub restore_lighting: bool,
    pub lights_off_when_locked: bool,
    pub lights_off_on_exit: bool,
    pub fade_lights: bool,
    pub find_wifi_lights: bool,

    pub use_glass: bool,
    pub transparency: f64,
    pub ambient_glow: bool,

    // Movement in the pictures. These start off if Windows is set to show fewer animations.
    pub spin_fans: bool,
    pub pop_on_hover: bool,
    pub show_input: bool,

    pub updates: Updates,
    /// The new version you already said "Later" to, so it doesn't ask twice.
    pub said_later_to: String,

    pub has_shown_tray_tip: bool,
    pub looks: BTreeMap<String, Option<SavedLook>>,
    pub scenes: Vec<SavedScene>,
}

impl Default for Settings {
    fn default() -> Settings {
        let moves = wants_animation();
        Settings {
            start_hidden: true,
            keep_running_when_closed: true,
            restore_lighting: true,
            lights_off_when_locked: false,
            lights_off_on_exit: false,
            fade_lights: true,
            find_wifi_lights: false, // Windows may ask about it, so only for people who want it
            use_glass: true,
            transparency: 50.0,
            ambient_glow: true,
            spin_fans: moves,
            pop_on_hover: moves,
            show_input: moves,
            updates: Updates::Ask,
            said_later_to: String::new(),
            has_shown_tray_tip: false,
            looks: BTreeMap::new(),
            scenes: Vec::new(),
        }
    }
}

/// What to do when there's a new version.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Updates {
    Ask,
    Automatic,
    /// Doesn't even look for one.
    Off,
}

/// False if Windows is set to show fewer animations.
pub fn wants_animation() -> bool {
    let mut on = BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    on.as_bool()
}

/// A look, written as plain text for the file.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SavedLook {
    pub effect: String,
    pub color: String,
    #[serde(default = "half")]
    pub speed: f64,
    #[serde(default = "full")]
    pub brightness: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub palette: Option<Vec<String>>,
}

fn half() -> f64 {
    0.5
}

fn full() -> f64 {
    1.0
}

impl SavedLook {
    pub fn from(look: &Look) -> SavedLook {
        SavedLook {
            effect: look.effect.id().to_string(),
            color: write_color(look.color),
            speed: look.speed,
            brightness: look.brightness,
            palette: look.palette.as_ref().map(|colors| colors.iter().map(|c| write_color(*c)).collect()),
        }
    }

    /// `None` if the file was edited into something that isn't a look.
    pub fn to_look(&self) -> Option<Look> {
        let palette = match &self.palette {
            Some(colors) if !colors.is_empty() => Some(colors.iter().map(|c| read_color(c)).collect::<Option<Vec<_>>>()?.into()),
            _ => None,
        };
        Some(Look {
            effect: *Effect::ALL.iter().find(|e| e.id() == self.effect)?,
            color: read_color(&self.color)?,
            speed: self.speed.clamp(0.0, 1.0),
            brightness: self.brightness.clamp(0.0, 1.0),
            palette,
        })
    }
}

fn write_color(c: Rgb) -> String {
    format!("#FF{:02X}{:02X}{:02X}", c.r, c.g, c.b)
}

/// Reads a color code such as #FF8800 or #FFFF8800.
pub fn read_color(text: &str) -> Option<Rgb> {
    let code = text.trim().trim_start_matches('#');
    if !matches!(code.len(), 6 | 8) || !code.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(code, 16).ok().map(Rgb::hex)
}

/// A scene you saved. `devices` is only there if they didn't all look the same.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SavedScene {
    #[serde(default)]
    pub name: String,
    pub look: SavedLook,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub devices: Option<BTreeMap<String, SavedLook>>,
}

impl SavedScene {
    pub fn to_scene(&self) -> Option<Scene> {
        let own = self.devices.iter().flatten().filter_map(|(device, saved)| Some((device.clone(), saved.to_look()?))).collect();
        Some(Scene { name: self.name.clone(), look: self.look.to_look()?, own })
    }
}

impl Settings {
    pub fn remember(&mut self, device: &str, look: &Look) {
        self.looks.insert(device.to_string(), Some(SavedLook::from(look)));
    }

    /// The look to bring back for each device. Empty if you'd rather leave the lights alone.
    pub fn looks_to_restore(&self) -> HashMap<String, Look> {
        if !self.restore_lighting {
            return HashMap::new();
        }
        self.looks.iter().filter_map(|(device, saved)| Some((device.clone(), saved.as_ref()?.to_look()?))).collect()
    }

    // ---- Saving and loading ----

    pub fn load() -> Settings {
        // If this fails, it's the first run or the file was damaged.
        std::fs::read(file()).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
    }

    /// Not being able to save shouldn't stop the lights from working, so problems are ignored.
    pub fn save(&self) {
        let file = file();
        if let (Some(folder), Ok(text)) = (file.parent(), serde_json::to_string_pretty(self)) {
            let _ = std::fs::create_dir_all(folder);
            let _ = std::fs::write(&file, text);
        }
    }
}

/// Forgets everything. Only used when Glowpane is being removed.
pub fn delete_all() -> std::io::Result<()> {
    let file = file();
    if file.exists() {
        std::fs::remove_file(&file)?;
    }
    if lights_file().exists() {
        std::fs::remove_file(lights_file())?;
    }
    if let Some(folder) = file.parent() {
        let _ = std::fs::remove_dir(folder); // only works if it's empty, which is what we want
    }
    Ok(())
}

/// What lights on your Wi-Fi gave Glowpane when you pressed their button, so you only have to do that once.
pub fn lights_file() -> PathBuf {
    file().with_file_name("lights.json")
}

fn file() -> PathBuf {
    system::folder(&system::ROAMING).join("Glowpane").join("settings.json")
}

// ---- Start with Windows. Windows keeps this list, so we ask it instead of saving our own copy. ----

const STARTUP_LIST: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APP_NAME: &str = "Glowpane";

/// Passed by Windows at sign-in, so we know we weren't opened by hand.
pub const STARTED_BY_WINDOWS: &str = "--startup";

pub fn starts_with_windows() -> bool {
    registry::read_text(STARTUP_LIST, APP_NAME).is_some()
}

pub fn set_starts_with_windows(on: bool, app: &Path) {
    if on {
        let _ = registry::write_text(STARTUP_LIST, APP_NAME, &format!("\"{}\" {STARTED_BY_WINDOWS}", app.display()));
    } else {
        registry::delete_value(STARTUP_LIST, APP_NAME);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exactly what the C# version writes, so updating keeps everyone's lighting.
    const OLD_FILE: &str = r##"{
      "StartHidden": false, "KeepRunningWhenClosed": true, "RestoreLighting": true, "Transparency": 72,
      "SomethingFromTheFuture": 5,
      "Looks": {
        "Corsair K70 Core RGB TKL": { "Effect": "Solid", "Color": "#FF00FF7C", "Speed": 1, "Brightness": 1 },
        "Fans": { "Effect": "Aurora", "Color": "#FFFF4A00", "Speed": 0.35, "Brightness": 0.5, "Palette": ["#FFFF4A00", "#FF8A1FE0"] },
        "Broken": { "Effect": "Disco", "Color": "#FF00FF7C", "Speed": 1, "Brightness": 1 },
        "Empty": null
      },
      "Scenes": [ { "Name": "Mine", "Look": { "Effect": "Comet", "Color": "#FF0040FF", "Speed": 0.5, "Brightness": 1 },
                    "Devices": { "Fans": { "Effect": "Fire", "Color": "#FFFF0000", "Speed": 0.5, "Brightness": 1 } } } ]
    }"##;

    #[test]
    fn reads_settings_from_the_old_version() {
        let settings: Settings = serde_json::from_str(OLD_FILE).unwrap();
        assert!(!settings.start_hidden && settings.fade_lights);
        assert_eq!(settings.updates, Updates::Ask);
        assert_eq!(settings.transparency, 72.0);
        let looks = settings.looks_to_restore();
        assert_eq!(looks.len(), 2);
        assert_eq!(looks["Corsair K70 Core RGB TKL"].color, Rgb::hex(0x00FF7C));
        assert_eq!(looks["Fans"].palette.as_ref().unwrap()[1], Rgb::hex(0x8A1FE0));
        let scene = settings.scenes[0].to_scene().unwrap();
        assert_eq!((scene.name.as_str(), scene.look.effect, scene.own["Fans"].effect), ("Mine", Effect::Comet, Effect::Fire));
    }

    #[test]
    fn writes_what_it_reads() {
        let settings: Settings = serde_json::from_str(OLD_FILE).unwrap();
        let again: Settings = serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(settings.looks_to_restore(), again.looks_to_restore());
        assert!(serde_json::to_string(&settings).unwrap().contains(r#""StartHidden":false"#));
    }

    #[test]
    fn color_codes() {
        assert_eq!(read_color("#ff8800"), Some(Rgb::hex(0xFF8800)));
        assert_eq!(read_color("#80FF8800"), Some(Rgb::hex(0xFF8800)));
        for wrong in ["", "#12345", "#GG0000", "red", "+12345", "#1234567"] {
            assert_eq!(read_color(wrong), None, "{wrong}");
        }
    }
}
