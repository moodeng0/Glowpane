using System.Windows.Media;

namespace Glowpane;

/// <summary>A finished look you can pick with one click.</summary>
/// <param name="Look">How everything looks, and the picture on its button.</param>
/// <param name="Own">Devices that had a different look when you saved the scene.</param>
public sealed record Scene(string Name, Look Look, IReadOnlyDictionary<string, Look>? Own = null)
{
    public Look LookFor(LightDevice device) => Own?.GetValueOrDefault(device.Key) ?? Look;

    /// <summary>
    /// The scenes that come with Glowpane. To add one, copy a line and change the colors. Its button gets a
    /// drawing if SceneArt.cs has one with the same name.
    /// </summary>
    public static readonly Scene[] BuiltIn =
    [
        Make("Sunset", EffectKind.Aurora, .35, "#FF4A00", "#FF9A00", "#FF1F6B", "#8A1FE0"),
        Make("Ocean", EffectKind.Aurora, .4, "#0050FF", "#00B4FF", "#00FFC8", "#0084FF"),
        Make("Neon", EffectKind.Aurora, .6, "#FF00A8", "#7A00FF", "#00D9FF"),
        Make("Forest", EffectKind.Aurora, .3, "#00C853", "#9BE800", "#00A86B", "#2E9E00"),
        Make("Galaxy", EffectKind.Twinkle, .5, "#6A3DFF", "#C04DFF", "#3D7BFF", "#FF5AC8"),
    ];

    /// <summary>The first color is the main one, for devices that can only show one.</summary>
    private static Scene Make(string name, EffectKind effect, double speed, params string[] colors)
    {
        var palette = new Palette(Array.ConvertAll(colors, c => (Color)ColorConverter.ConvertFromString(c)));
        return new Scene(name, new Look(effect, palette.Colors[0], speed) { Palette = palette });
    }
}