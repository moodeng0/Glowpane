using System.Diagnostics;
using System.IO;
using Microsoft.Win32;

namespace Glowpane;

/// <summary>
/// Puts Glowpane on this PC, and takes it off again. The installer and the app are the same file:
/// a downloaded copy shows the installer, and the installed copy runs the app.
/// </summary>
public static class Installer
{
    public const string RemoveArgument = "--uninstall";

    // Your own user folder, so Glowpane itself doesn't need administrator permission.
    private static readonly string Folder = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "Glowpane");
    private static readonly string AppPath = Path.Combine(Folder, "Glowpane.exe");
    private static readonly string StartMenuShortcut = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.Programs), "Glowpane.lnk");
    private static readonly string DesktopShortcut = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), "Glowpane.lnk");

    // Windows shows everything listed here under Settings > Apps.
    private const string AppsListEntry = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\Glowpane";

    public static string Version => typeof(Installer).Assembly.GetName().Version!.ToString(3);
    public static long AppSize => new FileInfo(Environment.ProcessPath!).Length;
    public static bool IsInstalled => File.Exists(AppPath);
    public static bool HasDesktopShortcut => File.Exists(DesktopShortcut);

    public static string? InstalledVersion
    {
        get
        {
            using var entry = Registry.CurrentUser.OpenSubKey(AppsListEntry);
            return entry?.GetValue("DisplayVersion") as string;
        }
    }

    /// <summary>
    /// True for a finished one-file copy that isn't the installed one, such as a download.
    /// While you're building Glowpane, Glowpane.dll sits next to it and it just runs as the app.
    /// </summary>
    public static bool IsSetupCopy =>
        !File.Exists(Path.Combine(AppContext.BaseDirectory, "Glowpane.dll"))
        && !string.Equals(Environment.ProcessPath, AppPath, StringComparison.OrdinalIgnoreCase);

    // ---- Installing ----

    public static async Task InstallAsync(bool startWithWindows, bool desktopShortcut, IProgress<SetupProgress> progress, CancellationToken cancel)
    {
        progress.Report(new("Copying Glowpane…", 0));
        await CloseRunningCopyAsync();
        Directory.CreateDirectory(Folder);

        // Copy to a spare name first, so stopping halfway never leaves a broken app behind.
        string spare = AppPath + ".new";
        try
        {
            await using (var from = File.OpenRead(Environment.ProcessPath!))
            await using (var to = File.Create(spare))
            {
                var buffer = new byte[1 << 20];
                for (int n; (n = await from.ReadAsync(buffer, cancel)) > 0;)
                {
                    await to.WriteAsync(buffer.AsMemory(0, n), cancel);
                    progress.Report(new("Copying Glowpane…", (double)to.Length / from.Length));
                }
            }
            await RetryAsync(() => File.Move(spare, AppPath, overwrite: true));
        }
        finally
        {
            File.Delete(spare);
        }

        MakeShortcut(StartMenuShortcut);
        if (desktopShortcut) MakeShortcut(DesktopShortcut);
        else File.Delete(DesktopShortcut);
        AppSettings.SetStartWithWindows(startWithWindows, AppPath);
        AddToAppsList();
    }

    /// <summary>Opens the installed app the way clicking its shortcut would, even if setup is running as administrator.</summary>
    public static void OpenApp() => Process.Start("explorer.exe", $"\"{AppPath}\"");

    private static void MakeShortcut(string path)
    {
        dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("WScript.Shell", throwOnError: true)!)!;
        dynamic shortcut = shell.CreateShortcut(path);
        shortcut.TargetPath = AppPath;
        shortcut.WorkingDirectory = Folder;
        shortcut.Description = "Control your RGB lighting";
        shortcut.Save();
    }

    private static void AddToAppsList()
    {
        using var entry = Registry.CurrentUser.CreateSubKey(AppsListEntry);
        entry.SetValue("DisplayName", "Glowpane");
        entry.SetValue("DisplayVersion", Version);
        entry.SetValue("DisplayIcon", AppPath);
        entry.SetValue("Publisher", "Glowpane");
        entry.SetValue("InstallLocation", Folder);
        entry.SetValue("UninstallString", $"\"{AppPath}\" {RemoveArgument}");
        entry.SetValue("EstimatedSize", (int)(new FileInfo(AppPath).Length / 1024)); // in KB
        entry.SetValue("NoModify", 1);
        entry.SetValue("NoRepair", 1);
    }

    // ---- Removing ----

    public static async Task RemoveAsync(bool alsoSettings)
    {
        await CloseRunningCopyAsync();
        AppSettings.SetStartWithWindows(false, AppPath);
        File.Delete(StartMenuShortcut);
        File.Delete(DesktopShortcut);
        if (alsoSettings) AppSettings.DeleteAll();
        Registry.CurrentUser.DeleteSubKeyTree(AppsListEntry, throwOnMissingSubKey: false);
    }

    /// <summary>
    /// A program can't delete itself while it's running, so this leaves a small hidden command behind that
    /// keeps trying for about 20 seconds. Call it right before closing.
    /// </summary>
    public static void DeleteAppAfterClosing()
    {
        string command = $"for /l %i in (1,1,20) do (del /f /q \"{AppPath}\" & if exist \"{AppPath}\" (ping -n 2 127.0.0.1 >nul) else (rmdir \"{Folder}\" & exit))";
        Process.Start(new ProcessStartInfo("cmd.exe", $"/d /c \"{command}\"")
        {
            UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = Path.GetTempPath(),
        });
    }

    // ---- Closing the copy that's running now ----

    /// <summary>The app listens for this and exits when it hears it.</summary>
    public const string CloseSignal = "Glowpane.Close";
    public const string OpenSignal = "Glowpane.Open";
    public const string SetupSignal = "Glowpane.Setup";

    private static async Task CloseRunningCopyAsync()
    {
        try
        {
            if (EventWaitHandle.TryOpenExisting(CloseSignal, out var close))
                using (close) close.Set();

            for (int i = 0; i < 40; i++)
            {
                if (!EventWaitHandle.TryOpenExisting(OpenSignal, out var open)) return;
                open.Dispose();
                await Task.Delay(250);
            }
        }
        catch (UnauthorizedAccessException) { } // it was started as administrator, so we're not allowed to close it
        throw new SetupException("Glowpane is still open. Right-click its icon near the clock, click Exit, then try again.");
    }

    // The file stays locked for a moment after the app closes.
    private static async Task RetryAsync(Action action)
    {
        for (int tries = 1; ; tries++)
        {
            try { action(); return; }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException && tries < 20) { }
            await Task.Delay(250);
        }
    }
}
