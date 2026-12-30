using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Windows;
using System.Windows.Media;
using Microsoft.Win32;

namespace Glowpane;

/// <summary>Your choices, saved in %AppData%\Glowpane\settings.json. Nothing leaves this PC.</summary>
public sealed class AppSettings
{
    public bool StartHidden { get; set; } = true;
    public bool KeepRunningWhenClosed { get; set; } = true;
    public bool RestoreLighting { get; set; } = true;
    public bool LightsOffWhenLocked { get; set; }
    public bool LightsOffOnExit { get; set; }
    public bool FadeLights { get; set; } = true;

    public bool UseGlass { get; set; } = true;
    public double Transparency { get; set; } = 50;
    public bool AmbientGlow { get; set; } = true;

    // Movement in the pictures. These start off if Windows is set to show fewer animations.
    public bool SpinFans { get; set; } = SystemParameters.ClientAreaAnimation;
    public bool PopOnHover { get; set; } = SystemParameters.ClientAreaAnimation;
    public bool ShowInput { get; set; } = SystemParameters.ClientAreaAnimation;

    public bool HasShownTrayTip { get; set; }
    public Dictionary<string, SavedLook> Looks { get; set; } = [];
    public List<SavedScene> Scenes { get; set; } = [];

    /// <summary>A look, written as plain text for the file.</summary>
    public sealed record SavedLook(string Effect, string Color, double Speed, double Brightness, string[]? Palette = null)
    {
        public static SavedLook From(Look look) => new(look.Effect.ToString(), look.Color.ToString(), look.Speed, look.Brightness,
            look.Palette?.Colors.Select(c => c.ToString()).ToArray());

        /// <summary>Null if the file was edited into something that isn't a look.</summary>
        public Look? ToLook()
        {
            if (!Enum.TryParse<EffectKind>(Effect, out var effect)) return null;
            try
            {
                return new Look(effect, Read(Color), Math.Clamp(Speed, 0, 1), Math.Clamp(Brightness, 0, 1))
                {
                    Palette = Palette is { Length: > 0 } ? new Palette(Array.ConvertAll(Palette, Read)) : null,
                };
            }
            catch (Exception ex) when (ex is FormatException or NullReferenceException)
            {
                return null;
            }
        }

        private static Color Read(string text) => (Color)ColorConverter.ConvertFromString(text);
    }

    /// <summary>A scene you saved. Devices is only there if they didn't all look the same.</summary>
    public sealed record SavedScene(string Name, SavedLook Look, Dictionary<string, SavedLook>? Devices = null)
    {
        public Scene? ToScene()
        {
            if (Look?.ToLook() is not { } look) return null;
            var own = new Dictionary<string, Look>();
            foreach (var (device, saved) in Devices ?? [])
                if (saved?.ToLook() is { } its) own[device] = its;
            return new Scene(Name ?? "", look, own.Count > 0 ? own : null);
        }
    }

    // ---- Remembering each device's look ----

    public void Remember(LightDevice device, Look look) => Looks[device.Key] = SavedLook.From(look);

    public Look? Recall(LightDevice device) =>
        RestoreLighting && Looks.TryGetValue(device.Key, out var saved) ? saved?.ToLook() : null;

    // ---- Saving and loading ----

    private static readonly string FilePath = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "Glowpane", "settings.json");
    private static readonly JsonSerializerOptions Readable = new()
    {
        WriteIndented = true, DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull,
    };

    public static AppSettings Load()
    {
        try
        {
            return JsonSerializer.Deserialize<AppSettings>(File.ReadAllText(FilePath)) ?? new AppSettings();
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or JsonException)
        {
            return new AppSettings(); // first run, or the file was damaged
        }
    }

    public void Save()
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(FilePath)!);
            File.WriteAllText(FilePath, JsonSerializer.Serialize(this, Readable));
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            // Not being able to save shouldn't stop the lights from working.
        }
    }

    /// <summary>Forgets everything. Only used when Glowpane is being removed.</summary>
    public static void DeleteAll()
    {
        string folder = Path.GetDirectoryName(FilePath)!;
        if (!Directory.Exists(folder)) return;
        File.Delete(FilePath); // the only file Glowpane keeps
        if (!Directory.EnumerateFileSystemEntries(folder).Any()) Directory.Delete(folder);
    }

    // ---- Start with Windows. Windows keeps this list, so we ask it instead of saving our own copy. ----

    private const string StartupList = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string AppName = "Glowpane";

    /// <summary>Passed by Windows at sign-in, so we know we weren't opened by hand.</summary>
    public const string StartedByWindows = "--startup";

    public static bool StartWithWindows
    {
        get
        {
            using var list = Registry.CurrentUser.OpenSubKey(StartupList);
            return list?.GetValue(AppName) is string;
        }
        set => SetStartWithWindows(value, Environment.ProcessPath!);
    }

    public static void SetStartWithWindows(bool on, string appPath)
    {
        using var list = Registry.CurrentUser.CreateSubKey(StartupList);
        if (on) list.SetValue(AppName, $"\"{appPath}\" {StartedByWindows}");
        else list.DeleteValue(AppName, throwOnMissingValue: false);
    }
}
