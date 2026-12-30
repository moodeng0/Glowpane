//! Finished looks you can pick with one click.

use std::collections::BTreeMap;

use super::device::Device;
use super::effects::{Effect, Look, Rgb};

#[derive(Clone)]
pub struct Scene {
    pub name: String,
    /// How everything looks, and the picture on its button.
    pub look: Look,
    /// Devices that had a different look when you saved the scene.
    pub own: BTreeMap<String, Look>,
}

impl Scene {
    pub fn look_for(&self, device: &Device) -> Look {
        self.own.get(&device.key).unwrap_or(&self.look).clone()
    }
}

/// The scenes that come with Glowpane. To add one, copy a line and change the colors. Its button gets a
/// drawing if scene_art.rs has one with the same name.
pub fn built_in() -> Vec<Scene> {
    vec![
        make("Sunset", Effect::Aurora, 0.35, &[0xFF4A00, 0xFF9A00, 0xFF1F6B, 0x8A1FE0]),
        make("Ocean", Effect::Aurora, 0.4, &[0x0050FF, 0x00B4FF, 0x00FFC8, 0x0084FF]),
        make("Neon", Effect::Aurora, 0.6, &[0xFF00A8, 0x7A00FF, 0x00D9FF]),
        make("Forest", Effect::Aurora, 0.3, &[0x00C853, 0x9BE800, 0x00A86B, 0x2E9E00]),
        make("Galaxy", Effect::Twinkle, 0.5, &[0x6A3DFF, 0xC04DFF, 0x3D7BFF, 0xFF5AC8]),
    ]
}

// The first color is the main one, for devices that can only show one.
fn make(name: &str, effect: Effect, speed: f64, colors: &[u32]) -> Scene {
    let palette: Vec<Rgb> = colors.iter().map(|c| Rgb::hex(*c)).collect();
    let look = Look { speed, palette: Some(palette.clone().into()), ..Look::new(effect, palette[0]) };
    Scene { name: name.to_string(), look, own: BTreeMap::new() }
}
