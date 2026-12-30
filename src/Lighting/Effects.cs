using System.Windows.Media;

namespace Glowpane;

public enum EffectKind { Solid, Breathing, ColorCycle, Rainbow, Aurora, Twinkle, Comet, Fire }

/// <summary>
/// A plain color for the lighting math. Windows' own Color type does slow extra work every time one is made,
/// and the effects make hundreds of thousands a second. The two swap places by themselves.
/// </summary>
public readonly record struct Rgb(byte R, byte G, byte B)
{
    public static implicit operator Rgb(Color c) => new(c.R, c.G, c.B);
    public static implicit operator Color(Rgb c) => Color.FromRgb(c.R, c.G, c.B);
}

/// <summary>Everything about how a device should be lit. Speed and brightness go from 0 to 1.</summary>
public sealed record Look(EffectKind Effect, Color Color, double Speed = .5, double Brightness = 1)
{
    public static readonly Look Off = new(EffectKind.Solid, Colors.Black);

    /// <summary>Several colors to use instead of one. Null means just use Color.</summary>
    public Palette? Palette { get; init; }
}

/// <summary>Colors that melt into each other, like a sunset. After the last one it goes back to the first.</summary>
public sealed class Palette(params Color[] colors) : IEquatable<Palette>
{
    private readonly Rgb[] _quick = Array.ConvertAll(colors, c => (Rgb)c);

    public IReadOnlyList<Color> Colors => colors;

    public Rgb At(double position)
    {
        double spot = (position % 1 + 1) % 1 * _quick.Length;
        int first = (int)spot;
        return ColorMath.Mix(_quick[first % _quick.Length], _quick[(first + 1) % _quick.Length], ColorMath.Smooth(spot - first));
    }

    public bool Equals(Palette? other) => other is not null && colors.SequenceEqual(other.Colors);
    public override bool Equals(object? other) => Equals(other as Palette);
    public override int GetHashCode() => colors.Aggregate(0, HashCode.Combine);
}

/// <summary>
/// The math behind each effect. For any light (x is left to right, y is top to bottom,
/// both 0 to 1) at any moment, it answers: what color should this light be?
/// To add your own effect, add a name to EffectKind, then add it to the lists below.
/// </summary>
public static class Effects
{
    public static readonly EffectKind[] All = Enum.GetValues<EffectKind>();

    public static string NameOf(EffectKind effect) => effect == EffectKind.ColorCycle ? "Cycle" : effect.ToString();

    /// <summary>False for effects that bring their own colors.</summary>
    public static bool UsesColor(EffectKind effect) =>
        effect is not (EffectKind.ColorCycle or EffectKind.Rainbow or EffectKind.Fire);

    /// <summary>Names other companies use for the same effect, for devices that run effects by themselves.</summary>
    public static string[] BuiltInNames(EffectKind effect) => effect switch
    {
        EffectKind.Breathing => ["Breathing", "Breathe", "Pulse"],
        EffectKind.ColorCycle => ["Spectrum Cycle", "Color Cycle", "Color Shift", "Cycle"],
        EffectKind.Rainbow => ["Rainbow Wave", "Rainbow", "Wave"],
        _ => [],
    };

    /// <summary>How fast an effect plays: a quarter speed up to 4 times speed.</summary>
    public static double RateOf(Look look) => .25 * Math.Pow(16, look.Speed);

    public static Rgb At(Look look, double x, double y, double time)
    {
        Rgb chosen = look.Color;
        if (look.Palette is { } palette)
            chosen = palette.At(x * .7 + y * .25 - (look.Effect == EffectKind.Solid ? 0 : time * .05));

        var color = look.Effect switch
        {
            EffectKind.Breathing => Breathing(chosen, time),
            EffectKind.ColorCycle => ColorMath.FromHsv(time * 36, 1, 1),
            EffectKind.Rainbow => ColorMath.FromHsv((x * .9 - time * .2) * 360, 1, 1),
            EffectKind.Aurora => Aurora(chosen, look.Palette is null ? 30 : 6, x, y, time),
            EffectKind.Twinkle => Twinkle(chosen, x, y, time),
            EffectKind.Comet => Comet(chosen, x, time),
            EffectKind.Fire => Fire(x, y, time),
            _ => chosen,
        };
        return ColorMath.Dim(color, look.Brightness);
    }

    // Fades down and back up every 4 seconds.
    private static Rgb Breathing(Rgb color, double time) =>
        ColorMath.Dim(color, .05 + .95 * Math.Pow(.5 - .5 * Math.Cos(time * Math.PI / 2), 1.4));

    // Slow waves that drift to the colors next to yours. A palette already has plenty of colors, so it drifts less.
    private static Rgb Aurora(Rgb color, double hueDrift, double x, double y, double time)
    {
        var (hue, strength, brightness) = ColorMath.ToHsv(color);
        double drift = Math.Sin(x * 3 + time * .7) + Math.Sin(y * 2.2 + x * 1.5 - time * .5);
        double wave = .6 + .4 * Math.Sin(x * 5 - time * .9 + y * 2);
        return ColorMath.FromHsv(hue + drift * hueDrift, strength, brightness * wave);
    }

    // Each light sparkles on its own schedule over a dim background.
    private static Rgb Twinkle(Rgb color, double x, double y, double time)
    {
        double seed = Math.Abs(Math.Sin(x * 127.1 + y * 311.7) * 43758.5453) % 1;
        double cycle = Math.Sin((time / (2.5 + seed * 2) + seed) * Math.PI * 2);
        return ColorMath.Dim(color, .07 + .93 * Math.Pow(Math.Max(0, cycle), 8));
    }

    // A bright head that flies left to right with a fading tail.
    private static Rgb Comet(Rgb color, double x, double time)
    {
        double behind = time * .45 % 1.6 - x;
        double glow = behind is >= 0 and < .55 ? Math.Pow(1 - behind / .55, 2) : 0;
        return ColorMath.Dim(color, .03 + .97 * glow);
    }

    // Hotter near the bottom, with flickering noise.
    private static Rgb Fire(double x, double y, double time)
    {
        double noise = .5 + .25 * Math.Sin(x * 9 + time * 3.1) + .25 * Math.Sin(x * 17 - time * 4.3 + y * 5);
        double heat = Math.Clamp(.2 + .7 * y + (noise - .5) * .9, 0, 1);
        return new Rgb(
            ColorMath.ToByte(heat * 1.7),
            ColorMath.ToByte((heat - .35) * .95),
            ColorMath.ToByte((heat - .92) * 1.2));
    }
}

public static class ColorMath
{
    public static byte ToByte(double value) => (byte)Math.Round(Math.Clamp(value, 0, 1) * 255);

    /// <summary>Turns a steady 0 to 1 into one that starts and stops gently.</summary>
    public static double Smooth(double t) => t * t * (3 - 2 * t);

    /// <summary>All of a at 0, all of b at 1.</summary>
    public static Rgb Mix(Rgb a, Rgb b, double amount) => new Rgb(
        (byte)(a.R + (b.R - a.R) * amount), (byte)(a.G + (b.G - a.G) * amount), (byte)(a.B + (b.B - a.B) * amount));

    public static Rgb Dim(Rgb c, double amount) =>
        new Rgb(ToByte(c.R / 255.0 * amount), ToByte(c.G / 255.0 * amount), ToByte(c.B / 255.0 * amount));

    /// <summary>Hue is 0 to 360. Strength and brightness are 0 to 1.</summary>
    public static Rgb FromHsv(double hue, double strength, double brightness)
    {
        hue = (hue % 360 + 360) % 360;
        byte Channel(double offset)
        {
            double k = (offset + hue / 60) % 6;
            return ToByte(brightness - brightness * strength * Math.Clamp(Math.Min(k, 4 - k), 0, 1));
        }
        return new Rgb(Channel(5), Channel(3), Channel(1));
    }

    public static (double Hue, double Strength, double Brightness) ToHsv(Rgb c)
    {
        double max = Math.Max(c.R, Math.Max(c.G, c.B)), range = max - Math.Min(c.R, Math.Min(c.G, c.B));
        double hue = 0;
        if (range > 0)
        {
            hue = max == c.R ? (c.G - c.B) / range
                : max == c.G ? (c.B - c.R) / range + 2
                : (c.R - c.G) / range + 4;
            hue = (hue * 60 + 360) % 360;
        }
        return (hue, max == 0 ? 0 : range / max, max / 255);
    }
}
