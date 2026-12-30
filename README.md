<div align="center">

<img src="assets/logo.png" width="96" alt="Glowpane logo">

# Glowpane

**One glass window for all your RGB, even when it comes from different brands.**

<img src="https://img.shields.io/badge/Windows-11-0078D6" alt="Windows 11">
<img src="https://img.shields.io/badge/made_with-Rust-B7410E" alt="Made with Rust">
<img src="https://img.shields.io/badge/license-GPL--3.0-2E7D32" alt="GPL-3.0 license">

**[Download](https://github.com/moodeng0/Glowpane/releases/latest)** |
[Report a bug](https://github.com/moodeng0/Glowpane/issues/new)

<img src="docs/glowpane.png" alt="Two Glowpane windows lighting a keyboard, mouse, fans and memory, one with the Ocean scene and one with Sunset">

</div>

## What is Glowpane?

Glowpane is a lighting app for PCs with RGB from more than one brand. It opens on pictures of the devices it found, each showing what its lights are doing right now. Pick an effect, a color and a speed, then use them on everything at once or on just one device.

There are no ads, no tracking and nothing to sign up for, and your settings stay on your PC.

## Features

- **Finds your devices by itself.** You see what's plugged into your PC, and nothing else.
- **8 lighting effects:** Solid, Breathing, Cycle, Rainbow, Aurora, Twinkle, Comet and Fire.
- **Scenes.** Sunset, Ocean, Neon, Forest and Galaxy light everything up in one click. You can save your own too.
- **Smooth fades.** New colors sweep across your devices instead of jumping.
- **Live pictures.** Fans spin, keys and mouse buttons react when you press them, and devices pop out when you point at them. You can switch each of those off.
- **Everything together, or one at a time.** Click a device to include it or leave it out.
- **Stays out of the way.** It can start with Windows, sit in the tray and bring your lighting back.
- **Light on your PC.** The installer is 1.4 MB, and Glowpane itself uses about 4 MB of memory in the tray.
- **Real glass.** On Windows 11 the window is blurred glass, and you choose how see-through it is.

## Supported devices

Glowpane can find many keyboards, mice, headsets, mouse pads, light strips, fans, motherboards and graphics cards. To check yours, open Glowpane: it only shows devices it has found on your PC.

Glowpane is new. So far it has been tested on real Corsair, Glorious and ASUS hardware. If something of yours is missing or acts up, please [report it](https://github.com/moodeng0/Glowpane/issues/new) and say which device it is. The **Device report** button in the settings makes a text file you can add.

These work without OpenRGB, because Glowpane talks to them itself:

- **Light strips and bulbs on your Wi-Fi** from WLED, Govee, LIFX and WiZ. Switch on **Find lights on my Wi-Fi** in the settings first. Govee lights also need **LAN Control** switched on in the Govee Home app, and not every Govee model has it.
- **Keyboards that work with the VIA app.** The whole keyboard shows one color at a time.
- **Roccat mice:** Burst, Kain, Kone, Kova, Nyth and Tyon, wired and wireless. The very old ones with only a few fixed colors aren't supported: the original Kone, Kova[+], Savu, Pyra and Lua. The Kone EMP and the 2016 Kova save every color in the mouse, so they show solid colors and Breathing but not the moving effects.
- **Hator Skyfall** keyboards and the **AULA SC620** mouse.

The Wi-Fi lights, VIA keyboards and Roccat mice are new and haven't been confirmed on real ones yet. If you have one, please [say how it goes](https://github.com/moodeng0/Glowpane/issues/new).

**Hator Skyfall** keyboards (65, 80 and 100, but not the MAG models): the Skyfall 80 Pro works on a real one with its cable. Wireless, the other keyboards and the SC620 haven't been confirmed yet, so if you have one, please say so too. The SC620 only has its own built-in effects, so it can't be set to a single color.

## Install

Made for Windows 11 (64-bit). Windows 10 should work too, but hasn't been tested.

1. Close other lighting apps, like SignalRGB, iCUE or Armoury Crate. They fight Glowpane over your lights.
2. Download **GlowpaneSetup.exe** from the [latest release](https://github.com/moodeng0/Glowpane/releases/latest) and open it.
3. Leave **Everything** selected and click **Install**. Windows asks for permission once.

> [!NOTE]
> Windows may say "Windows protected your PC". That's because Glowpane isn't signed with a paid certificate yet. If you downloaded it from this page, click **More info**, then **Run anyway**.

To remove it, go to Windows **Settings > Apps**.

## Privacy

**Glowpane doesn't collect anything about you.** It only uses the internet during setup, to download the parts it needs to control your lights. If you switch on **Find lights on my Wi-Fi**, it also looks for lights on your home network, and that stays on your network.

**It can't see what you type in other apps.** Keys only light up in the picture while you're using Glowpane, and nothing you press is saved or sent.

## Build from source

You need Windows, [Rust](https://rustup.rs) and [LLVM-MinGW](https://github.com/mstorsjo/llvm-mingw). To get both:

```powershell
winget install Rustlang.Rustup
winget install MartinStorsjo.LLVM-MinGW.UCRT
```

Then open a new terminal in the Glowpane folder:

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnullvm
cargo +stable-x86_64-pc-windows-gnullvm build --release
```

That makes `target\release\Glowpane.exe`, which opens as the installer. There's more in [docs/building.md](docs/building.md).

## License

Glowpane is free software under the [GPL-3.0 license](LICENSE). You can use, change and share it. If you share your own version, share its code under the same license.

Glowpane controls most lights through [OpenRGB](https://openrgb.org), a separate free program that the installer downloads for you. The devices that work without it are listed [above](#supported-devices). Some of the messages for Roccat mice and Wi-Fi lights were learned from OpenRGB, [Eruption](https://github.com/eruption-project/eruption), [roccat-tools](https://sourceforge.net/projects/roccat/), [libratbag](https://github.com/libratbag/libratbag) and [pywizlight](https://github.com/sbidy/pywizlight), which are free software too. Glowpane isn't affiliated with OpenRGB or with any of the brands mentioned here.

<a href="https://github.com/moodeng0/Glowpane/releases/latest"><img src="https://img.shields.io/github/v/release/moodeng0/Glowpane?style=for-the-badge&color=FF6B4A&labelColor=17151A" alt="Latest release"></a>
<img src="https://img.shields.io/badge/built_with-Rust-17151A?style=for-the-badge&labelColor=17151A&logo=rust&logoColor=white" alt="Built with Rust">
