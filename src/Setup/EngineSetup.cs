using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Net.Http;
using System.Security.Cryptography;
using System.Text.Json;

namespace Glowpane;

/// <summary>A setup problem, worded so it can be shown to the user as it is.</summary>
public sealed class SetupException(string message) : Exception(message);

/// <summary>How far along setup is. Done goes from 0 to 1.</summary>
public readonly record struct SetupProgress(string Text, double Done);

/// <summary>
/// Gets OpenRGB, the free program that talks to the lights, onto a PC that doesn't have it yet.
/// It comes straight from its official download page, so Glowpane doesn't carry a copy.
/// </summary>
public static class EngineSetup
{
    private sealed record Part(string Name, string FileName, long Size, string Sha256, string Url);

    // OpenRGB can't start without this, and its own installer doesn't include it.
    private static readonly Part Runtime = new("the Microsoft C++ runtime", "vc_redist.x64.exe", 18_863_624,
        "9c02c9ed120f671b900e6b9471d890e3b2414117a7e53f4ae2e855466fa2b7c9",
        "https://download.visualstudio.microsoft.com/download/pr/78d061c5-9ef3-42ab-98ed-3309d1095dc4/9C02C9ED120F671B900E6B9471D890E3B2414117A7E53F4AE2E855466FA2B7C9/VC_redist.x64.exe");

    private static readonly Part OpenRgb = new("OpenRGB", "OpenRGB.msi", 23_345_664,
        "a4ce48a5e1532750ad4f5248424d42f7f2c710775cee88db070ccdb63c549caa",
        "https://github.com/CalcProgrammer1/OpenRGB/releases/download/release_1.1/OpenRGB_1.1_Windows_64_8e16de2.msi");

    // Every OpenRGB check that reaches into RAM or the motherboard's internal wiring. Some DDR5 memory has been
    // damaged this way (OpenRGB issue #4934), so on a new install they all start switched off.
    private static readonly string[] RiskyChecks =
    [
        "Corsair DRAM", "Corsair Vengeance RGB DRAM", "Crucial Ballistix", "ENE SMBus DRAM", "Gigabyte RGB Fusion 2 DRAM",
        "HyperX DRAM", "Kingston Fury DDR4 DRAM", "Kingston Fury DDR5 DRAM", "Patriot Viper", "Patriot Viper Steel",
        "T-Force Xtreem DDR4 DRAM", "ASRock Motherboard SMBus Controllers", "ASUS Aura SMBus Motherboard",
        "EVGA Motherboard SMBus Controllers", "Gigabyte RGB Fusion", "Gigabyte RGB Fusion 2 SMBus",
    ];

    private static readonly string Folder =
        Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "OpenRGB");

    /// <summary>Where OpenRGB is, or null if it isn't installed.</summary>
    public static string? OpenRgbPath => Path.Combine(Folder, "OpenRGB.exe") is var path && File.Exists(path) ? path : null;

    public static bool IsNeeded => OpenRgbPath is null;
    public static long DownloadSize => Missing.Sum(p => p.Size);

    private static Part[] Missing => !IsNeeded ? [] : HasRuntime ? [OpenRgb] : [Runtime, OpenRgb];

    private static bool HasRuntime =>
        new[] { "msvcp140.dll", "msvcp140_codecvt_ids.dll", "vcruntime140.dll", "vcruntime140_1.dll" }
            .All(file => File.Exists(Path.Combine(Environment.SystemDirectory, file)));

    /// <summary>Downloads what's missing, then asks Windows for permission to install it.</summary>
    public static async Task InstallAsync(IProgress<SetupProgress> progress, CancellationToken cancel)
    {
        var parts = Missing;
        if (parts.Length == 0) return;

        var folder = Directory.CreateTempSubdirectory("Glowpane-");
        try
        {
            long total = parts.Sum(p => p.Size), before = 0;
            using var web = new HttpClient { Timeout = Timeout.InfiniteTimeSpan };
            foreach (var part in parts)
            {
                await DownloadAsync(web, part, Path.Combine(folder.FullName, part.FileName),
                    got => progress.Report(new($"Downloading {part.Name}…", .9 * (before + got) / total)), cancel);
                before += part.Size;
            }

            progress.Report(new("Setting up OpenRGB. Click Yes if Windows asks.", .9));
            await RunAsAdminAsync(folder.FullName);
            if (IsNeeded) throw new SetupException("OpenRGB didn't install. Try again in a minute.");
        }
        finally
        {
            try { folder.Delete(recursive: true); }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { } // Windows clears this folder itself
        }
    }

    private static async Task DownloadAsync(HttpClient web, Part part, string path, Action<long> report, CancellationToken cancel)
    {
        // Give up if nothing at all arrives for 30 seconds.
        using var stalled = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        stalled.CancelAfter(TimeSpan.FromSeconds(30));
        try
        {
            using var reply = await web.GetAsync(part.Url, HttpCompletionOption.ResponseHeadersRead, stalled.Token);
            reply.EnsureSuccessStatusCode();
            await using var from = await reply.Content.ReadAsStreamAsync(stalled.Token);
            await using var to = File.Create(path);
            var buffer = new byte[81920];
            long got = 0;
            for (int n; (n = await from.ReadAsync(buffer, stalled.Token)) > 0;)
            {
                await to.WriteAsync(buffer.AsMemory(0, n), stalled.Token);
                report(got += n);
                stalled.CancelAfter(TimeSpan.FromSeconds(30));
            }
        }
        catch (Exception ex) when (ex is HttpRequestException or HttpIOException
                                   || (ex is OperationCanceledException && !cancel.IsCancellationRequested))
        {
            throw new SetupException($"Couldn't download {part.Name}. Check your internet connection and try again.");
        }

        using var file = File.OpenRead(path);
        if (!IsGenuine(file, part)) throw new SetupException($"The download of {part.Name} was damaged. Try again.");
    }

    private static bool IsGenuine(Stream file, Part part) =>
        Convert.ToHexString(SHA256.HashData(file)).Equals(part.Sha256, StringComparison.OrdinalIgnoreCase);

    // ---- The part that needs administrator permission. It runs in a second, windowless copy of Glowpane. ----

    public const string AdminArgument = "--install-engine";
    private const int Failed = -1, NotGenuine = -2;

    private static async Task RunAsAdminAsync(string folder)
    {
        try
        {
            using var helper = Process.Start(new ProcessStartInfo(Environment.ProcessPath!)
            {
                Verb = "runas", UseShellExecute = true, ArgumentList = { AdminArgument, folder },
            })!;
            await helper.WaitForExitAsync();
            if (helper.ExitCode == 0) return;
            throw new SetupException(helper.ExitCode == 1618
                ? "Windows is busy installing something else. Wait a minute, then try again."
                : $"OpenRGB didn't install (code {helper.ExitCode}). Restart your PC and try again.");
        }
        catch (Win32Exception ex) when (ex.NativeErrorCode == 1223)
        {
            throw new SetupException("OpenRGB needs your permission to install. Try again and click Yes.");
        }
    }

    /// <summary>Installs the downloaded files. Returns 0 if everything went well.</summary>
    public static int InstallAsAdmin(string folder)
    {
        try
        {
            foreach (var part in new[] { Runtime, OpenRgb })
            {
                string path = Path.Combine(folder, part.FileName);
                if (!File.Exists(path)) continue;

                // Holding the file open means nobody can swap it between the check and the install.
                using var held = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
                if (!IsGenuine(held, part)) return NotGenuine;

                int code;
                if (part == Runtime)
                {
                    code = Run(path, "/install /quiet /norestart");
                    if (code == 1638) code = 0; // a newer one is already there
                }
                else
                {
                    SwitchOffRiskyChecks();
                    code = Run(Path.Combine(Environment.SystemDirectory, "msiexec.exe"), $"/i \"{path}\" ADDLOCAL=ALL /qn /norestart");
                }
                if (code is not (0 or 3010)) return code; // 3010 = fine, but wants a restart at some point
            }
            return 0;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or Win32Exception)
        {
            return Failed;
        }
    }

    // OpenRGB starts looking for devices the moment it's installed, so this has to be there first.
    private static void SwitchOffRiskyChecks()
    {
        string path = Path.Combine(Folder, "service_config", "OpenRGB.json");
        if (File.Exists(path)) return;
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        var checks = RiskyChecks.ToDictionary(name => name, _ => false);
        File.WriteAllText(path, JsonSerializer.Serialize(new { Detectors = new { detectors = checks } }));
    }

    private static int Run(string program, string arguments)
    {
        using var process = Process.Start(new ProcessStartInfo(program, arguments) { UseShellExecute = false, CreateNoWindow = true })!;
        process.WaitForExit();
        return process.ExitCode;
    }
}
