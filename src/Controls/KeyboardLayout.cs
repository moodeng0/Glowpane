using System.Runtime.InteropServices;

namespace Glowpane;

/// <summary>One key in the keyboard picture. Place is its scan code, and Width 1 is a normal letter key.</summary>
public sealed record KeySpot(double Width, int Place, string Label, int Rows = 1)
{
    public bool IsGap => Place < 0;
}

/// <summary>Where every key sits, row by row from the top.</summary>
public static class KeyboardLayout
{
    public static readonly KeySpot[][] Main =
    [
        [Named(1, 0x01, "Esc"), Gap(1), Named(1, 0x3B, "F1"), Named(1, 0x3C, "F2"), Named(1, 0x3D, "F3"), Named(1, 0x3E, "F4"),
         Gap(.5), Named(1, 0x3F, "F5"), Named(1, 0x40, "F6"), Named(1, 0x41, "F7"), Named(1, 0x42, "F8"),
         Gap(.5), Named(1, 0x43, "F9"), Named(1, 0x44, "F10"), Named(1, 0x57, "F11"), Named(1, 0x58, "F12")],
        [Letter(0x29), .. Letters(0x02, 12), Named(2, 0x0E, "Back")],
        [Named(1.5, 0x0F, "Tab"), .. Letters(0x10, 12), Letter(0x2B, 1.5)],
        [Named(1.75, 0x3A, "Caps"), .. Letters(0x1E, 11), Named(2.25, 0x1C, "Enter")],
        [Named(2.25, 0x2A, "Shift"), .. Letters(0x2C, 10), Named(2.75, 0x36, "Shift")],
        [Named(1.25, 0x1D, "Ctrl"), Named(1.25, 0xE05B, "Win"), Named(1.25, 0x38, "Alt"), Named(6.25, 0x39, ""),
         Named(1.25, 0xE038, "Alt"), Named(1.25, 0xE05C, "Fn"), Named(1.25, 0xE05D, "Menu"), Named(1.25, 0xE01D, "Ctrl")],
    ];

    public static readonly KeySpot[][] Arrows =
    [
        [Named(1, 0xE037, "Prt"), Named(1, 0x46, "Scr"), Named(1, 0x45, "Pse")],
        [Named(1, 0xE052, "Ins"), Named(1, 0xE047, "Home"), Named(1, 0xE049, "PgUp")],
        [Named(1, 0xE053, "Del"), Named(1, 0xE04F, "End"), Named(1, 0xE051, "PgDn")],
        [],
        [Gap(1), Named(1, 0xE048, "\u2191")],
        [Named(1, 0xE04B, "\u2190"), Named(1, 0xE050, "\u2193"), Named(1, 0xE04D, "\u2192")],
    ];

    public static readonly KeySpot[][] Numbers =
    [
        [],
        [Named(1, 0xE045, "Num"), Named(1, 0xE035, "/"), Named(1, 0x37, "*"), Named(1, 0x4A, "-")],
        [Named(1, 0x47, "7"), Named(1, 0x48, "8"), Named(1, 0x49, "9"), Named(1, 0x4E, "+", rows: 2)],
        [Named(1, 0x4B, "4"), Named(1, 0x4C, "5"), Named(1, 0x4D, "6")],
        [Named(1, 0x4F, "1"), Named(1, 0x50, "2"), Named(1, 0x51, "3"), Named(1, 0xE01C, "Ent", rows: 2)],
        [Named(2, 0x52, "0"), Named(1, 0x53, ".")],
    ];

    private static KeySpot Named(double width, int place, string label, int rows = 1) => new(width, place, label, rows);
    private static KeySpot Gap(double width) => new(width, -1, "");
    private static KeySpot Letter(int place, double width = 1) => new(width, place, PrintedOn(place));
    private static IEnumerable<KeySpot> Letters(int first, int count) => Enumerable.Range(first, count).Select(place => Letter(place));

    // Asks Windows what this key types, so a French or German keyboard shows its own letters.
    private static string PrintedOn(int place)
    {
        const uint placeToKey = 1, keyToLetter = 2;
        char letter = (char)(MapVirtualKey(MapVirtualKey((uint)place, placeToKey), keyToLetter) & 0x7FFF);
        return letter > ' ' ? char.ToUpperInvariant(letter).ToString() : "";
    }

    [DllImport("user32.dll", EntryPoint = "MapVirtualKeyW")]
    private static extern uint MapVirtualKey(uint code, uint type);
}
