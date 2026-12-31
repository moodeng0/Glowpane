# Working on Glowpane

The build steps are in the [README](../README.md#build-from-source). `cargo test` checks the parts that don't need a
window.

Any copy of `Glowpane.exe` outside the install folder opens as the installer.

## Try changes without touching your real lights

Set `GLOWPANE_TEST` to a port number and a folder, such as `6799;C:\glowpane-test`, and run a pretend OpenRGB on
that port. Settings, shortcuts and the installed copy then go in that folder, and windows open off-screen.

To try an update, put a newer `GlowpaneSetup.exe` in an `Update` folder inside it, next to a `latest.json` in the form
GitHub's [latest release](https://api.github.com/repos/moodeng0/Glowpane/releases/latest) has. Only the installed copy
looks for updates.

## Where things are

| Folder | What's in it |
|---|---|
| `src\lighting` | Effects, scenes and talking to the lights |
| `src\setup` | Installing, updating and removing |
| `src\ui` | The windows and everything drawn in them |

Most devices go through OpenRGB. Glowpane talks to these directly, from files in `src\lighting`:

| File | Devices |
|---|---|
| `roccat.rs`, `roccat_saved.rs` | Roccat mice |
| `via.rs` | Keyboards that work with the VIA app |
| `skyfall.rs` | Hator Skyfall keyboards |
| `sc620.rs` | The AULA SC620 mouse |
| `wifi` | Lights on your Wi-Fi, with one file for each brand |
