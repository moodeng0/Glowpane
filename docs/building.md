# Working on Glowpane

The build steps are in the [README](../README.md#build-from-source). `cargo test` checks the parts that don't need a
window.

Any copy of `Glowpane.exe` outside the install folder opens as the installer.

## Try changes without touching your real lights

Set `GLOWPANE_TEST` to a port number and a folder, such as `6799;C:\glowpane-test`, and run a pretend OpenRGB on
that port. Settings, shortcuts and the installed copy then go in that folder, and windows open off-screen.

## Where things are

| Folder | What's in it |
|---|---|
| `src\lighting` | Effects, scenes and talking to the lights |
| `src\setup` | Installing, updating and removing |
| `src\ui` | The windows and everything drawn in them |

Most devices go through OpenRGB. `src\lighting\sc620.rs` talks to the AULA SC620 mouse
directly, and `skyfall.rs` to Hator Skyfall keyboards.
