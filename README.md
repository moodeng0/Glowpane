<div align="center">

<img src="src/Assets/logo.png" width="96" alt="Glowpane logo">

# Glowpane

**One glass window for all your RGB, even when it comes from different brands.**

<a href="https://github.com/c0hpopo/Glowpane/releases/latest"><img src="https://img.shields.io/badge/release-0.6.1-FF6B4A?style=for-the-badge&labelColor=17151A" alt="Release 0.6.1"></a>
<img src="https://img.shields.io/badge/built_with-C%23-17151A?style=for-the-badge&labelColor=17151A&logo=dotnet&logoColor=white" alt="Built with C#">

<img src="https://img.shields.io/badge/Windows-11-0078D6" alt="Windows 11">
<img src="https://img.shields.io/badge/made_with-.NET_10-512BD4" alt="Made with .NET 10">
<img src="https://img.shields.io/badge/license-GPL--3.0-2E7D32" alt="GPL-3.0 license">

**[Download](https://github.com/c0hpopo/Glowpane/releases/latest)** ·
[Features](#features) ·
[Supported devices](#supported-devices) ·
[Install](#install) ·
[Build from source](#build-from-source) ·
[Report a bug](https://github.com/c0hpopo/Glowpane/issues/new)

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
- **Real glass.** On Windows 11 the window is blurred glass, and you choose how see-through it is.

## Supported devices

Glowpane can find many keyboards, mice, headsets, mouse pads, light strips, fans, motherboards and graphics cards. To check yours, open Glowpane: it only shows devices it has found on your PC.

Glowpane is new. So far it has been tested on real Corsair, Glorious and ASUS hardware. If something of yours is missing or acts up, please [report it](https://github.com/c0hpopo/Glowpane/issues/new) and say which device it is.

## Install

Made for Windows 11 (64-bit). Windows 10 should work too, but hasn't been tested.

1. Close other lighting apps, like SignalRGB, iCUE or Armoury Crate. They fight Glowpane over your lights.
2. Download **GlowpaneSetup.exe** from the [latest release](https://github.com/c0hpopo/Glowpane/releases/latest) and open it.
3. Leave **Everything** selected and click **Install**. Windows asks for permission once.

> [!NOTE]
> Windows may say "Windows protected your PC". That's because Glowpane isn't signed with a paid certificate yet. If you downloaded it from this page, click **More info**, then **Run anyway**.

To remove it, go to Windows **Settings > Apps**.

## Privacy

**Glowpane doesn't collect anything about you.** It only uses the internet during setup, to download the parts it needs to control your lights.

**It can't see what you type in other apps.** Keys only light up in the picture while you're using Glowpane, and nothing you press is saved or sent.

## Build from source

You need Windows and the [.NET 10 SDK](https://dotnet.microsoft.com/download).

```powershell
dotnet run --project src        # start the app
dotnet publish src -c Release   # make Release\GlowpaneSetup.exe
```

If Glowpane is already running, exit it from the tray first.

## License

Glowpane is free software under the [GPL-3.0 license](LICENSE). You can use, change and share it. If you share your own version, share its code under the same license.

Glowpane controls your lights through [OpenRGB](https://openrgb.org), a separate free program that the installer downloads for you. Glowpane isn't affiliated with OpenRGB or with any of the brands mentioned here.
