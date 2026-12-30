using System.Windows;
using Microsoft.Win32;

namespace Glowpane;

/// <summary>Starts everything up, and shuts it all down again.</summary>
public partial class App : Application
{
    private readonly LightEngine _engine = new();
    private readonly List<(EventWaitHandle Signal, RegisteredWaitHandle Wait)> _signals = [];
    private AppSettings _settings = new();
    private TrayIcon? _tray;
    private Window? _window;
    private bool _lightsOffByTray, _isLocked;

    /// <summary>True once we're really closing, not just hiding in the tray.</summary>
    public bool IsExiting { get; private set; }

    protected override void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);

        // The installer starts this copy with administrator permission. It has no window.
        if (e.Args is [EngineSetup.AdminArgument, var folder])
        {
            Shutdown(EngineSetup.InstallAsAdmin(folder));
            return;
        }

        bool isRemoving = e.Args.Contains(Installer.RemoveArgument);
        bool isSetup = isRemoving || Installer.IsSetupCopy;
        if (!Listen(isSetup ? Installer.SetupSignal : Installer.OpenSignal, OpenWindow))
        {
            IsExiting = true;
            Shutdown();
            return;
        }

        if (isSetup)
        {
            _window = new SetupWindow(isRemoving);
            _window.Closed += (_, _) => Shutdown();
            OpenWindow();
            return;
        }

        Listen(Installer.CloseSignal, Quit);
        _settings = AppSettings.Load();
        _engine.SavedLook = _settings.Recall;
        _engine.FadeIn = _settings.FadeLights;
        _window = new MainWindow(this, _settings, _engine);
        _tray = new TrayIcon(OpenWindow, off => { _lightsOffByTray = off; UpdateLightsOff(); }, Quit);
        SystemEvents.SessionSwitch += OnSessionSwitch;
        _engine.Start();

        bool startedByWindows = e.Args.Contains(AppSettings.StartedByWindows);
        if (!startedByWindows || !_settings.StartHidden) OpenWindow();
    }

    /// <summary>
    /// Waits for a signal from another copy of Glowpane. If another copy is already waiting for the same one,
    /// this sends it the signal instead (so it shows its window) and returns false.
    /// </summary>
    private bool Listen(string name, Action action)
    {
        EventWaitHandle signal;
        bool isFirst;
        try
        {
            signal = new EventWaitHandle(false, EventResetMode.AutoReset, name, out isFirst);
        }
        catch (UnauthorizedAccessException)
        {
            MessageBox.Show("Glowpane is already open, but it was started as administrator. Look for its icon near the clock.", "Glowpane");
            return false;
        }
        if (!isFirst)
        {
            signal.Set();
            signal.Dispose();
            return false;
        }
        var wait = ThreadPool.RegisterWaitForSingleObject(signal,
            (_, _) => Dispatcher.BeginInvoke(action), null, Timeout.Infinite, executeOnlyOnce: false);
        _signals.Add((signal, wait));
        return true;
    }

    public void OpenWindow()
    {
        if (_window is null || IsExiting) return;
        _window.Show();
        if (_window.WindowState == WindowState.Minimized) _window.WindowState = WindowState.Normal;
        _window.Activate();
    }

    public void HideToTray()
    {
        _window?.Hide();
        if (_settings.HasShownTrayTip) return;
        _settings.HasShownTrayTip = true;
        _settings.Save();
        _tray?.ShowTip("Glowpane is still running", "It keeps your lighting going. Right-click this icon to exit.");
    }

    public async void Quit()
    {
        if (IsExiting) return;
        IsExiting = true;
        _window?.Hide();
        await _engine.StopAsync(_settings.LightsOffOnExit);
        Shutdown();
    }

    // Windows is shutting down or signing out, so don't hide in the tray.
    protected override void OnSessionEnding(SessionEndingCancelEventArgs e)
    {
        IsExiting = true;
        base.OnSessionEnding(e);
    }

    protected override void OnExit(ExitEventArgs e)
    {
        SystemEvents.SessionSwitch -= OnSessionSwitch;
        foreach (var (signal, wait) in _signals)
        {
            wait.Unregister(null);
            signal.Dispose();
        }
        _tray?.Dispose();
        base.OnExit(e);
    }

    private void OnSessionSwitch(object sender, SessionSwitchEventArgs e)
    {
        if (e.Reason == SessionSwitchReason.SessionLock) _isLocked = true;
        else if (e.Reason == SessionSwitchReason.SessionUnlock) _isLocked = false;
        else return;
        UpdateLightsOff();
    }

    private void UpdateLightsOff() =>
        _engine.LightsOff = _lightsOffByTray || (_isLocked && _settings.LightsOffWhenLocked);
}
