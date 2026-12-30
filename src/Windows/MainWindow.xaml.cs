using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;

namespace Glowpane;

/// <summary>The main window. It connects the buttons and sliders to the lights.</summary>
public partial class MainWindow : Window
{
    private readonly App _app;
    private readonly AppSettings _settings;
    private readonly LightEngine _engine;
    private readonly DispatcherTimer _frames;
    private readonly Stopwatch _clock = Stopwatch.StartNew();
    private readonly Dictionary<EffectKind, (RadioButton Button, LookPicture Picture)> _effects = [];
    private readonly List<SceneTile> _scenes = [];
    private readonly HashSet<string> _leftOut = [];
    private readonly LiveInput _input = new();

    private Look _look = new(EffectKind.Solid, Colors.Red);
    private bool _isShowingLook; // true while we move the sliders ourselves
    private bool _isGettingOpenRgb;

    public MainWindow(App app, AppSettings settings, LightEngine engine)
    {
        _app = app;
        _settings = settings;
        _engine = engine;
        InitializeComponent();
        Height = Math.Clamp(SystemParameters.WorkArea.Height - 16, MinHeight, Height); // smaller on small screens
        AddEffectButtons();
        AddSceneButtons();
        ShowLook(_look);

        Picker.ColorPicked += (color, isFinal) => Change(_look with { Color = color, Palette = null }, isFinal);
        SpeedSlider.Settled += () => Change(_look, isFinal: true, device => device.Look ?? _look);
        BrightnessSlider.Settled += () => Change(_look, isFinal: true, device => device.Look ?? _look);

        // The engine works on its own thread, so hop back to the window's thread first.
        _engine.DevicesChanged += () => Dispatcher.BeginInvoke(ShowDevices);
        _engine.Disconnected += () => Dispatcher.BeginInvoke(ShowDisconnected);

        _frames = new DispatcherTimer(DispatcherPriority.Render) { Interval = TimeSpan.FromMilliseconds(33) };
        _frames.Tick += (_, _) => DrawFrame();
        IsVisibleChanged += (_, _) => PauseOrPlay();
        StateChanged += (_, _) => OnWindowStateChanged();
        SourceInitialized += (_, _) => ApplyAppearance();
        Activated += (_, _) => SetFrameRate();
        Deactivated += (_, _) => { _input.ReleaseAll(); SetFrameRate(); };
    }

    private IEnumerable<DeviceCard> AllCards => Cards.Children.Cast<DeviceCard>();

    // ---- Devices ----

    private void ShowDevices()
    {
        foreach (var card in AllCards.Where(c => c.Device.LightCount > 0))
            Remember(card);
        var notSetUp = AllCards.Where(c => c.Device.LightCount == 0).Select(c => c.Device.Key).ToHashSet();
        var alreadyHere = AllCards.Select(c => c.Device.Key).ToHashSet();

        Cards.Children.Clear();
        // Only show what was really detected and has lights, or has fan headers you can set up.
        var devices = _engine.Devices.Where(d => d.LightCount > 0 || d.HasHeaders).OrderBy(d => d.Kind switch
        {
            DeviceKind.Keyboard => 0,
            DeviceKind.Mouse => 1,
            _ => 2 + (int)d.Kind,
        });
        foreach (var device in devices)
        {
            var card = new DeviceCard(device, !_leftOut.Contains(device.Key), _settings, _input);
            if (SystemParameters.ClientAreaAnimation && !alreadyHere.Contains(device.Key)) card.Arrive(Cards.Children.Count);
            card.IncludedChanged += () => { Remember(card); OnIncludedChanged(); };
            card.SetUpClicked += OpenHeaderSetup;
            Cards.Children.Add(card);

            // Fans that were just set up join in with everything else.
            if (card.IsIncluded && device.Look is null && notSetUp.Contains(device.Key))
            {
                device.SetLook(_look, isFinal: true, _settings.FadeLights);
                _settings.Remember(device, _look);
                _settings.Save();
            }
        }

        int ready = AllCards.Count(c => c.Device.LightCount > 0);
        StatusText.Text = ready == 1 ? "1 device ready" : $"{ready} devices ready";
        FixButton.Visibility = Visibility.Collapsed;
        EmptyText.Text = Cards.Children.Count > 0 ? ""
            : "No lights found. Plug in a device that has RGB lighting and it will show up here.";
        OnIncludedChanged();

        // Show what the lights are doing now.
        if (AllCards.FirstOrDefault(c => c.IsIncluded && c.Device.Look is not null) is { } lit)
            ShowLook(lit.Device.Look!);
    }

    private void Remember(DeviceCard card)
    {
        if (card.IsIncluded) _leftOut.Remove(card.Device.Key);
        else _leftOut.Add(card.Device.Key);
    }

    private void OnIncludedChanged()
    {
        var included = AllCards.Where(c => c.IsIncluded).ToList();
        DevicesHint.Text = included.Count == 0 && Cards.Children.Count > 0
            ? "Nothing selected. Click a device to change it."
            : "Click to include or leave out";
        if (included is [{ Device.Look: { } look }]) ShowLook(look);
        else ShowCurrent();
    }

    private void ShowDisconnected()
    {
        Cards.Children.Clear();
        if (_isGettingOpenRgb) return;
        bool isInstalled = !EngineSetup.IsNeeded;
        StatusText.Text = "Can't reach your lights";
        EmptyText.Text = isInstalled
            ? "Glowpane uses OpenRGB to talk to your devices, and it isn't running."
            : "Glowpane uses a free program called OpenRGB to talk to your devices. Get it, and your devices will show up here.";
        FixButton.Content = isInstalled ? "Start OpenRGB" : "Get OpenRGB";
        FixButton.Visibility = Visibility.Visible;
    }

    private async void Fix_Click(object sender, RoutedEventArgs e)
    {
        if (EngineSetup.OpenRgbPath is not { } path)
        {
            await GetOpenRgbAsync();
            return;
        }
        try
        {
            Process.Start(new ProcessStartInfo(path, "--server --startminimized") { UseShellExecute = true });
        }
        catch (Win32Exception)
        {
            StatusText.Text = "That didn't open. Try starting OpenRGB yourself.";
        }
        _engine.TryNow();
    }

    private async Task GetOpenRgbAsync()
    {
        _isGettingOpenRgb = true;
        FixButton.IsEnabled = false;
        string result = "OpenRGB is ready. Looking for your devices…";
        try
        {
            await EngineSetup.InstallAsync(new Progress<SetupProgress>(p =>
            {
                if (_isGettingOpenRgb) StatusText.Text = p.Text;
            }), CancellationToken.None);
        }
        catch (SetupException ex)
        {
            result = ex.Message;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or Win32Exception)
        {
            result = $"That didn't work: {ex.Message}";
        }
        _isGettingOpenRgb = false;
        FixButton.IsEnabled = true;
        StatusText.Text = result;
        _engine.TryNow();
    }

    private void OpenHeaderSetup(LightDevice device) =>
        new HeaderWindow(device, _engine, _settings) { Owner = this }.ShowDialog();

    // ---- Choosing a look ----

    private void AddEffectButtons()
    {
        foreach (var effect in Effects.All)
        {
            var picture = new LookPicture();
            var button = new RadioButton
            {
                Style = (Style)FindResource("PictureButton"),
                Content = PictureLabel.Put(picture, Effects.NameOf(effect), out _),
            };
            AutomationProperties.SetName(button, Effects.NameOf(effect));
            button.Checked += (_, _) => { if (!_isShowingLook) Change(_look with { Effect = effect }, isFinal: true); };
            _effects[effect] = (button, picture);
            EffectButtons.Children.Add(button);
        }
    }

    // ---- Scenes ----

    private void AddSceneButtons()
    {
        SceneButtons.Children.Clear();
        _scenes.Clear();
        foreach (var scene in Scene.BuiltIn) AddSceneButton(scene, isOwn: false);
        foreach (var saved in _settings.Scenes)
        {
            if (saved?.ToScene() is not { } scene) continue;
            var tile = AddSceneButton(scene, isOwn: true);
            var current = saved;
            tile.Renamed += name =>
            {
                int place = _settings.Scenes.IndexOf(current);
                if (place < 0) return;
                _settings.Scenes[place] = current = current with { Name = name };
                _settings.Save();
            };
            tile.Deleted += () =>
            {
                _settings.Scenes.Remove(current);
                _settings.Save();
                AddSceneButtons();
            };
        }

        var add = new Button { Style = (Style)FindResource("AddButton"), Content = "Save this look", FontSize = 12 };
        add.ToolTip = "Keeps what your lights are doing now, so you can bring it back with one click";
        add.Click += (_, _) => SaveScene();
        SceneButtons.Children.Add(add);
        ShowCurrent();
    }

    private SceneTile AddSceneButton(Scene scene, bool isOwn)
    {
        var tile = new SceneTile(scene, isOwn);
        tile.Picked += () => Change(scene.Look, isFinal: true, scene.LookFor);
        _scenes.Add(tile);
        SceneButtons.Children.Add(tile);
        return tile;
    }

    private void SaveScene()
    {
        var looks = AllCards.Where(c => c.Device.Look is not null).ToDictionary(c => c.Device.Key, c => c.Device.Look!);
        bool allSame = looks.Values.All(look => look == _look);
        _settings.Scenes.Add(new AppSettings.SavedScene("My scene", AppSettings.SavedLook.From(_look),
            allSame ? null : looks.ToDictionary(l => l.Key, l => AppSettings.SavedLook.From(l.Value))));
        _settings.Save();
        AddSceneButtons();
        _scenes[^1].StartNaming();
    }


    // ---- Changing the lights ----

    private void Slider_ValueChanged(object sender, RoutedPropertyChangedEventArgs<double> e)
    {
        if (_isShowingLook || !IsInitialized) return;
        // Only touch what the slider is for, so devices with different effects keep them.
        Look Move(Look look) => sender == SpeedSlider ? look with { Speed = e.NewValue } : look with { Brightness = e.NewValue };
        Change(Move(_look), isFinal: false, device => Move(device.Look ?? _look));
    }

    /// <summary>Gives every included device this look.</summary>
    /// <param name="lookFor">Picks a different look for some devices.</param>
    private void Change(Look look, bool isFinal, Func<LightDevice, Look>? lookFor = null)
    {
        bool isNewEffect = look.Effect != _look.Effect;

        // Start them all at the same moment so they stay in step.
        double? time = isNewEffect ? 0 : null;
        foreach (var device in AllCards.Where(c => c.IsIncluded).Select(c => c.Device))
        {
            var its = lookFor?.Invoke(device) ?? look;
            if (its.Effect == look.Effect) time ??= device.Time;
            // Dragging should feel instant, so only fade when you jump to something new.
            device.SetLook(its, isFinal, fade: isFinal && _settings.FadeLights, its.Effect == look.Effect ? time : null);
            if (isFinal) _settings.Remember(device, its);
        }
        if (isFinal) _settings.Save();
        ShowLook(look);
    }

    /// <summary>
    /// Outlines the effect and scene your chosen devices are showing. If they're all doing something
    /// different, nothing gets an outline.
    /// </summary>
    private void ShowCurrent()
    {
        var devices = AllCards.Where(c => c.IsIncluded).Select(c => c.Device).ToList();
        bool wasShowing = _isShowingLook;
        _isShowingLook = true;
        foreach (var (effect, (button, _)) in _effects)
            button.IsChecked = devices.Count > 0 && devices.All(d => d.Look?.Effect == effect);
        foreach (var tile in _scenes)
            tile.IsCurrent = devices.Count > 0 && devices.All(d => d.Look == tile.Scene.LookFor(d));
        _isShowingLook = wasShowing;
    }

    /// <summary>Moves the buttons and sliders to match a look, without changing any lights.</summary>
    private void ShowLook(Look look)
    {
        _isShowingLook = true;
        _look = look;
        SpeedSlider.Value = look.Speed;
        BrightnessSlider.Value = look.Brightness;
        SpeedSlider.IsEnabled = look.Effect != EffectKind.Solid;
        if (Picker.Color != look.Color) Picker.SetColor(look.Color);
        bool usesColor = Effects.UsesColor(look.Effect);
        Picker.IsEnabled = usesColor;
        Picker.Opacity = usesColor ? 1 : .35;
        ColorHint.Text = !usesColor ? $"{Effects.NameOf(look.Effect)} brings its own colors"
            : look.Palette is not null ? "Using a mix. Pick one to change it."
            : "";
        ShowCurrent();
        _isShowingLook = false;
    }

    // ---- Animation. It only runs while the window can be seen. ----

    private void DrawFrame()
    {
        double passed = Math.Min(_clock.Elapsed.TotalSeconds, .1);
        _clock.Restart();
        foreach (var (effect, (_, picture)) in _effects)
        {
            picture.Look = new Look(effect, _look.Color) { Palette = _look.Palette };
            picture.Advance(passed);
        }
        foreach (var tile in _scenes) tile.Picture.Advance(passed);
        _input.Advance(passed);
        foreach (var card in AllCards) card.Refresh(_engine.LightsOff, passed);
        if (_settings.AmbientGlow) DrawGlow();
    }

    private void DrawGlow()
    {
        var main = AllCards.FirstOrDefault(c => c.IsIncluded) ?? AllCards.FirstOrDefault();
        var top = main?.ColorAt(.15, .5) ?? Colors.Black;
        var bottom = main?.ColorAt(.85, .5) ?? Colors.Black;
        GlowTop.Color = Color.FromArgb(0x5C, top.R, top.G, top.B);
        GlowTopEdge.Color = Color.FromArgb(0, top.R, top.G, top.B);
        GlowBottom.Color = Color.FromArgb(0x42, bottom.R, bottom.G, bottom.B);
        GlowBottomEdge.Color = Color.FromArgb(0, bottom.R, bottom.G, bottom.B);
    }

    private void PauseOrPlay() => _frames.IsEnabled = IsVisible && WindowState != WindowState.Minimized;

    // Extra smooth while you're using the window, and easier on the PC while it's just sitting there.
    private void SetFrameRate() => _frames.Interval = TimeSpan.FromMilliseconds(IsActive ? 16 : 33);

    // ---- Window ----

    /// <summary>Applies everything under Look and Pictures in the settings.</summary>
    public void ApplyAppearance()
    {
        _input.IsOn = _settings.ShowInput;
        _engine.FadeIn = _settings.FadeLights;
        Glass.Apply(this, _settings);
        Root.Background = Glass.TintFor(_settings);
        Glow.Visibility = _settings.AmbientGlow ? Visibility.Visible : Visibility.Collapsed;
    }

    // A button you clicked would normally keep listening for Space, Enter and the arrow keys. Let go of it,
    // so trying out your keyboard doesn't switch things on and off. The Tab key still works as usual.
    protected override void OnPreviewMouseUp(MouseButtonEventArgs e)
    {
        base.OnPreviewMouseUp(e);
        Dispatcher.BeginInvoke(() =>
        {
            if (Keyboard.FocusedElement is ButtonBase) Keyboard.ClearFocus();
        }, DispatcherPriority.Background);
    }

    // Tapping Alt or F10 would open an invisible menu that swallows the next key.
    protected override void OnPreviewKeyDown(KeyEventArgs e)
    {
        base.OnPreviewKeyDown(e);
        if (e.Key == Key.System && e.SystemKey is Key.LeftAlt or Key.RightAlt or Key.F10) e.Handled = true;
    }

    private void Settings_Click(object sender, RoutedEventArgs e) =>
        new SettingsWindow(_app, _settings, this) { Owner = this }.ShowDialog();

    private void Minimize_Click(object sender, RoutedEventArgs e) => WindowState = WindowState.Minimized;

    private void Maximize_Click(object sender, RoutedEventArgs e) =>
        WindowState = WindowState == WindowState.Maximized ? WindowState.Normal : WindowState.Maximized;

    private void Close_Click(object sender, RoutedEventArgs e) => Close();

    protected override void OnClosing(CancelEventArgs e)
    {
        base.OnClosing(e);
        if (_app.IsExiting) return;
        e.Cancel = true;
        if (_settings.KeepRunningWhenClosed) _app.HideToTray();
        else _app.Quit();
    }

    private void OnWindowStateChanged()
    {
        PauseOrPlay();
        bool isMaximized = WindowState == WindowState.Maximized;
        // Windows pushes a maximized window slightly past the screen edges, so pull it back in.
        Root.Margin = new Thickness(isMaximized ? 7 : 0);
        MaximizeButton.Content = isMaximized ? "\uE923" : "\uE922";
    }
}
