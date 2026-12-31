//! Glowpane: one glass window for all your RGB.

#![windows_subsystem = "windows"] // no black command window behind the app

mod app;
mod lighting;
mod settings;
mod setup;
mod system;
mod ui;

use std::path::Path;

use setup::{engine_setup, installer, other_apps};

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();

    // The installer starts this copy with administrator permission. It has no window.
    if let [first, folder] = &words[..]
        && first == engine_setup::ADMIN_ARGUMENT
    {
        std::process::exit(engine_setup::install_as_admin(Path::new(folder)));
    }

    if words == [other_apps::ADMIN_ARGUMENT] {
        return other_apps::stop_all();
    }

    let has = |word: &str| words.iter().any(|w| w == word);
    let is_removing = has(installer::REMOVE_ARGUMENT);
    let result = if is_removing || installer::is_setup_copy() {
        app::run_setup(is_removing)
    } else {
        app::run_app(app::Start {
            by_windows: has(settings::STARTED_BY_WINDOWS),
            is_updated: has(installer::UPDATED_ARGUMENT),
            is_hidden: has(installer::HIDDEN_ARGUMENT),
        })
    };
    if let Err(problem) = result {
        app::say(&format!("Glowpane couldn't start: {}", problem.message()));
    }
}
