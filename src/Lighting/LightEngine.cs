using System.Collections.Concurrent;
using System.Diagnostics;
using System.IO;
using System.Net.Sockets;
using System.Windows.Media;

namespace Glowpane;

/// <summary>
/// Runs in the background for as long as the app is open. About 30 times a second it works
/// out what each light should be and sends it (about 10 times a second for RAM). It also
/// reconnects if the connection drops.
/// </summary>
public sealed class LightEngine
{
    private static readonly TimeSpan FrameTime = TimeSpan.FromMilliseconds(33);

    private readonly LightClient _client = new();
    private readonly ConcurrentQueue<Func<Task>> _jobs = new();
    private readonly CancellationTokenSource _stop = new();
    private readonly SemaphoreSlim _tryNow = new(0, 1);
    private Task _running = Task.CompletedTask;
    private volatile IReadOnlyList<LightDevice> _devices = [];
    private volatile bool _listChanged;

    /// <summary>These two run on a background thread.</summary>
    public event Action? DevicesChanged;
    public event Action? Disconnected;

    /// <summary>Finds the look that was saved for a device. Returns null to leave it alone.</summary>
    public Func<LightDevice, Look?> SavedLook { get; set; } = _ => null;

    public IReadOnlyList<LightDevice> Devices => _devices;
    public volatile bool LightsOff;

    /// <summary>Light devices up from left to right when they're found, instead of all at once.</summary>
    public volatile bool FadeIn = true;

    public void Start()
    {
        _client.DeviceListChanged += () => _listChanged = true;
        _running = Task.Run(RunAsync);
    }

    /// <summary>Skips the wait before the next connection attempt.</summary>
    public void TryNow()
    {
        if (_tryNow.CurrentCount == 0) _tryNow.Release();
    }

    public void SetLightCount(LightDevice device, LightZone zone, int count) => _jobs.Enqueue(async () =>
    {
        await _client.SetLightCountAsync(device, zone, count);
        _listChanged = true;
    });

    public async Task StopAsync(bool turnLightsOff)
    {
        _stop.Cancel();
        await _running;
        if (turnLightsOff)
        {
            try
            {
                foreach (var device in _devices)
                    await ShowAsync(device, Look.Off);
                await Task.Delay(150); // give the last colors time to arrive
            }
            catch (Exception ex) when (IsConnectionProblem(ex)) { }
        }
        _client.Dispose();
    }

    private async Task RunAsync()
    {
        while (!_stop.IsCancellationRequested)
        {
            try
            {
                await _client.ConnectAsync(_stop.Token);
                await LoadDevicesAsync();
                await PlayAsync();
            }
            catch (OperationCanceledException) when (_stop.IsCancellationRequested)
            {
                return;
            }
            catch (Exception ex) when (IsConnectionProblem(ex))
            {
                _client.Dispose();
                _devices = [];
                Disconnected?.Invoke();
            }

            try { await _tryNow.WaitAsync(TimeSpan.FromSeconds(5), _stop.Token); }
            catch (OperationCanceledException) { return; }
        }
    }

    private async Task PlayAsync()
    {
        using var timer = new PeriodicTimer(FrameTime);
        var clock = Stopwatch.StartNew();
        while (await timer.WaitForNextTickAsync(_stop.Token))
        {
            _client.ThrowIfClosed();
            while (_jobs.TryDequeue(out var job)) await job();
            if (_listChanged)
            {
                await Task.Delay(400, _stop.Token); // several changes often arrive together
                await LoadDevicesAsync();
            }

            double passed = Math.Min(clock.Elapsed.TotalSeconds, .1);
            clock.Restart();
            foreach (var device in _devices)
            {
                if (device.Look is not { } newest) continue;
                device.Advance(passed);
                if (!device.TakeTurn()) continue;

                var look = LightsOff ? Look.Off : device.HasLiveColors ? newest : device.SettledLook;
                if (look is not null) await ShowAsync(device, look);
            }
        }
    }

    private async Task LoadDevicesAsync()
    {
        _listChanged = false;
        var before = _devices;
        var found = await _client.GetDevicesAsync();
        var timesSeen = new Dictionary<string, int>();
        int arrivals = 0;
        foreach (var device in found)
        {
            // Two identical RAM sticks have the same name, so number them.
            int copy = timesSeen[device.Name] = timesSeen.GetValueOrDefault(device.Name) + 1;
            device.Key = copy == 1 ? device.Name : $"{device.Name} #{copy}";

            if (before.FirstOrDefault(d => d.Key == device.Key) is { Look: not null } old)
            {
                device.ContinueFrom(old);
            }
            else if (SavedLook(device) is { } saved)
            {
                if (AlreadyShows(device, device.Simplify(saved))) device.AssumeLook(saved);
                else if (FadeIn && device.LightCount > 0) device.Arrive(saved, wait: arrivals++ * .18);
                else device.SetLook(saved, isFinal: true);
            }
            else if (device.FirstColor != Colors.Black)
            {
                device.AssumeLook(new Look(EffectKind.Solid, device.FirstColor));
            }
        }
        _devices = found;
        DevicesChanged?.Invoke();
    }

    // ---- Lighting one device ----

    private async Task ShowAsync(LightDevice device, Look look)
    {
        if (device.LightCount == 0) return;
        if (device.HasLiveColors) await PlayFrameAsync(device, look);
        else await SaveLookAsync(device, look);
    }

    private async Task PlayFrameAsync(LightDevice device, Look look)
    {
        bool isOff = look == Look.Off;
        bool isStill = look.Effect == EffectKind.Solid && (isOff || !device.IsFading);
        if (isStill && device.WasStill && look == device.LastSent) return;
        if (device.LastSent is null) await _client.UseCustomColorsAsync(device);

        await _client.SetColorsAsync(device,
            Array.ConvertAll(device.Positions, p => isOff ? default : device.ColorAt(p.X, p.Y)));
        device.LastSent = look;
        device.WasStill = isStill;
    }

    // For devices that save what they're told: send it once and let them do the rest.
    private async Task SaveLookAsync(LightDevice device, Look wanted)
    {
        // Only save again if the device would really look different.
        var look = device.Simplify(wanted);
        bool isSame = device.LastSent is { } last && look == device.Simplify(last);
        device.LastSent = wanted;
        if (isSame) return;

        if (device.BuiltIn(look.Effect) is { } builtIn)
        {
            await _client.SetModeAsync(device, Prepare(builtIn, look));
        }
        else if (device.CustomMode is { } custom && custom.Has(LightMode.HasPerLightColor))
        {
            var color = ColorMath.Dim(look.Color, look.Brightness);
            await _client.UseCustomColorsAsync(device);
            await _client.SetColorsAsync(device, Array.ConvertAll(device.Positions, _ => color));
        }
        else if (device.CustomMode is { } fixedColor)
        {
            await _client.SetModeAsync(device, Prepare(fixedColor, look));
        }
    }

    private static LightMode Prepare(LightMode mode, Look look)
    {
        // Some devices count speed backwards, so the "minimum" can be the bigger number.
        static uint Between(uint min, uint max, double amount) => (uint)Math.Round(min + ((double)max - min) * amount);

        bool hasBrightness = mode.Has(LightMode.HasBrightness);
        var ready = new LightMode
        {
            Index = mode.Index, Name = mode.Name, Value = mode.Value, Flags = mode.Flags,
            SpeedMin = mode.SpeedMin, SpeedMax = mode.SpeedMax,
            BrightnessMin = mode.BrightnessMin, BrightnessMax = mode.BrightnessMax,
            ColorsMin = mode.ColorsMin, ColorsMax = mode.ColorsMax,
            Speed = mode.Has(LightMode.HasSpeed) ? Between(mode.SpeedMin, mode.SpeedMax, look.Speed) : mode.Speed,
            Brightness = hasBrightness ? Between(mode.BrightnessMin, mode.BrightnessMax, look.Brightness) : mode.Brightness,
            Direction = mode.Direction, ColorMode = mode.ColorMode, Colors = mode.Colors,
        };
        if (mode.Has(LightMode.HasOwnColor))
        {
            Color color = ColorMath.Dim(look.Color, hasBrightness ? 1 : look.Brightness);
            ready.ColorMode = 2; // 2 = use the mode's own colors
            ready.Colors = [.. Enumerable.Repeat(color, (int)Math.Max(1, mode.ColorsMin))];
        }
        return ready;
    }

    // Lets us skip a needless save when the device is already showing the right thing.
    private static bool AlreadyShows(LightDevice device, Look look)
    {
        if (device.HasLiveColors || device.ActiveMode < 0 || device.ActiveMode >= device.Modes.Count) return false;
        var active = device.Modes[device.ActiveMode];
        if (device.BuiltIn(look.Effect) is not { } builtIn)
            return active == device.CustomMode && (Rgb)device.FirstColor == ColorMath.Dim(look.Color, look.Brightness);

        var wanted = Prepare(builtIn, look);
        return active == builtIn && active.Speed == wanted.Speed && active.Brightness == wanted.Brightness
            && active.Colors.SequenceEqual(wanted.Colors);
    }

    private static bool IsConnectionProblem(Exception ex) =>
        ex is IOException or SocketException or OperationCanceledException or TimeoutException or ObjectDisposedException;
}
