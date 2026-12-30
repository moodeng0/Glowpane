using System.Windows;
using System.Windows.Media;

namespace Glowpane;

/// <summary>What sort of thing a device is. The numbers match OpenRGB's list.</summary>
public enum DeviceKind
{
    Motherboard, Memory, GraphicsCard, Cooler, LedStrip, Keyboard, Mouse, MouseMat, Headset, HeadsetStand,
    Gamepad, Light, Speaker, Virtual, Storage, Case, Microphone, Accessory, Keypad, Laptop, Monitor, Other,
}

/// <summary>A lighting mode that is built into a device.</summary>
public sealed class LightMode
{
    public const uint HasSpeed = 1 << 0, HasBrightness = 1 << 4, HasPerLightColor = 1 << 5,
                      HasOwnColor = 1 << 6, SavesAutomatically = 1 << 9;

    public int Index;
    public string Name = "";
    public int Value;
    public uint Flags, SpeedMin, SpeedMax, BrightnessMin, BrightnessMax, ColorsMin, ColorsMax;
    public uint Speed, Brightness, Direction, ColorMode;
    public Color[] Colors = [];

    public bool Has(uint flag) => (Flags & flag) != 0;
}

/// <summary>A group of lights on a device, such as one fan header.</summary>
public sealed record LightZone(int Index, string Name, int LightCount, int Min, int Max)
{
    /// <summary>True for headers where only you know how many lights are plugged in.</summary>
    public bool CanResize => Min != Max;
}

/// <summary>One device with lights, and how it should look.</summary>
public sealed class LightDevice
{
    public required int Index { get; init; }
    public required string Name { get; init; }
    public required DeviceKind Kind { get; init; }
    public required IReadOnlyList<LightMode> Modes { get; init; }
    public required IReadOnlyList<LightZone> Zones { get; init; }

    /// <summary>Where each light sits, from 0 to 1 across and down.</summary>
    public required Point[] Positions { get; init; }
    public required int ActiveMode { get; init; }
    public required Color FirstColor { get; init; }

    /// <summary>A name that stays the same between runs, used to remember this device's look.</summary>
    public string Key { get; set; } = "";

    public int LightCount => Positions.Length;
    public bool HasHeaders => Zones.Any(z => z.CanResize);

    /// <summary>The mode where we choose every color ourselves.</summary>
    public LightMode? CustomMode => Find("Direct") ?? Find("Custom") ?? Find("Static");

    /// <summary>
    /// True if we can send colors many times a second. Some devices save every color to their
    /// own memory, which wears out, so those only get a color once you've finished choosing.
    /// </summary>
    public bool HasLiveColors =>
        CustomMode is { Name: not "Static" } mode && !mode.Has(LightMode.SavesAutomatically);

    // ---- How it should look ----

    /// <summary>The newest look, even while a slider is still moving. Null means "leave it alone".</summary>
    public Look? Look => _top?.Look;

    /// <summary>The last look you finished choosing.</summary>
    public Look? SettledLook { get; private set; }

    /// <summary>How far along the animation is.</summary>
    public double Time => _top?.Time ?? 0;

    public Look? LastSent { get; set; }

    /// <summary>True if the last thing we sent wasn't moving, so there's no need to send it again.</summary>
    public bool WasStill { get; set; }

    // A new look goes on top of the old one and covers it from left to right.
    private sealed class Layer(Look look, Look shown, double time)
    {
        public readonly Look Look = look;
        public readonly Look Shown = shown; // what this device makes of it
        public double Time = time;
        public double Progress = 1;         // 0 is hidden, 1 covers everything, and below 0 it's still waiting its turn
        public double FadeSeconds = 1;
        public Layer? Under;                // what was there before. Null means darkness.
    }
    private volatile Layer? _top;

    public bool IsFading => _top is { Progress: < 1 };

    // RAM lights share a slow connection with other parts of the motherboard, so leave gaps.
    private long MinimumGap => Kind == DeviceKind.Memory ? 90 : 0;
    private long _lastTurn;

    /// <summary>True if enough time has passed to send to this device again.</summary>
    public bool TakeTurn()
    {
        long now = Environment.TickCount64;
        if (now - _lastTurn < MinimumGap) return false;
        _lastTurn = now;
        return true;
    }

    /// <param name="fade">Melt into it, instead of jumping.</param>
    /// <param name="time">Where in the animation to start. Leave it out to carry on from here.</param>
    public void SetLook(Look look, bool isFinal, bool fade = false, double? time = null)
    {
        if (isFinal) SettledLook = look;
        var old = _top;
        var next = new Layer(look, Simplify(look), time ?? old?.Time ?? 0);
        if (old is not null && look == old.Look)
        {
            // Nothing new to show, so let any fade carry on.
            (next.Under, next.Progress, next.FadeSeconds) = (old.Under, old.Progress, old.FadeSeconds);
        }
        else if (fade && HasLiveColors)
        {
            (next.Under, next.Progress, next.FadeSeconds) = (old, 0, .7);
        }
        _top = next;
    }

    /// <summary>Lights up from darkness.</summary>
    /// <param name="wait">How long to stay dark first, so devices can light up one after another.</param>
    public void Arrive(Look look, double wait)
    {
        SetLook(look, isFinal: true);
        if (!HasLiveColors) return;
        const double seconds = 1.2;
        _top = new Layer(look, Simplify(look), 0) { Progress = -wait / seconds, FadeSeconds = seconds };
    }

    /// <summary>Records what the device already shows, without sending anything.</summary>
    public void AssumeLook(Look look)
    {
        SetLook(look, isFinal: true);
        LastSent = look;
    }

    /// <summary>Carries on from an older copy of the same device, after the list was loaded again.</summary>
    public void ContinueFrom(LightDevice old)
    {
        _top = old._top;
        SettledLook = old.Look;
        if (!HasLiveColors) LastSent = old.LastSent;
    }

    /// <summary>Moves the animation and any fade along.</summary>
    public void Advance(double seconds)
    {
        for (var layer = _top; layer is not null; layer = layer.Under)
        {
            layer.Time += seconds * Effects.RateOf(layer.Look);
            layer.Progress = Math.Min(1, layer.Progress + seconds / layer.FadeSeconds);
            if (layer.Progress >= 1) layer.Under = null; // fully covered, so forget it
        }
    }

    /// <summary>The color at a spot on the device right now. Both numbers go from 0 to 1.</summary>
    public Rgb ColorAt(double x, double y) => ColorOf(_top, x, y);

    private static Rgb ColorOf(Layer? layer, double x, double y)
    {
        if (layer is null) return default; // black
        double progress = layer.Progress;
        if (progress >= 1) return Effects.At(layer.Shown, x, y, layer.Time);

        const double softness = .8; // how wide the melting edge is
        double covered = Math.Clamp((progress * (1 + softness) - x) / softness, 0, 1);
        var under = covered < 1 ? ColorOf(layer.Under, x, y) : default;
        return covered <= 0 ? under
            : ColorMath.Mix(under, Effects.At(layer.Shown, x, y, layer.Time), ColorMath.Smooth(covered));
    }

    public LightMode? BuiltIn(EffectKind effect) =>
        Effects.BuiltInNames(effect).Select(Find).FirstOrDefault(m => m is not null);

    /// <summary>True if this device can play the effect, either from us or by itself.</summary>
    public bool CanShow(EffectKind effect) =>
        effect == EffectKind.Solid || HasLiveColors || BuiltIn(effect) is not null;

    /// <summary>
    /// What the device can really show of a look. Without live colors that's one color at a time, and just a
    /// solid one if it doesn't have the effect built in.
    /// </summary>
    public Look Simplify(Look look) =>
        HasLiveColors ? look
        : BuiltIn(look.Effect) is not null ? look with { Palette = null }
        : new Look(EffectKind.Solid, look.Color, Brightness: look.Brightness);

    private LightMode? Find(string name) =>
        Modes.FirstOrDefault(m => m.Name.Equals(name, StringComparison.OrdinalIgnoreCase));
}
