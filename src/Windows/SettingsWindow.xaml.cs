using System.Windows;

namespace Glowpane;

/// <summary>The settings window. Every change is applied and saved right away.</summary>
public partial class SettingsWindow : Window
{
    private readonly App _app;
    private readonly AppSettings _settings;
    private readonly MainWindow _main;
    private bool _isShowingSettings = true; // true while we fill in the boxes ourselves

    public SettingsWindow(App app, AppSettings settings, MainWindow main)
    {
        _app = app;
        _settings = settings;
        _main = main;
        InitializeComponent();
        ShowSettings();
        TransparencySlider.Settled += _settings.Save;
        SourceInitialized += (_, _) => ApplyAppearance();
    }

    private void ShowSettings()
    {
        _isShowingSettings = true;
        StartBox.IsChecked = AppSettings.StartWithWindows;
        HiddenBox.IsChecked = _settings.StartHidden;
        HiddenBox.IsEnabled = StartBox.IsChecked == true;
        KeepRunningBox.IsChecked = _settings.KeepRunningWhenClosed;
        OffOnExitBox.IsChecked = _settings.LightsOffOnExit;
        RestoreBox.IsChecked = _settings.RestoreLighting;
        FadeBox.IsChecked = _settings.FadeLights;
        LockBox.IsChecked = _settings.LightsOffWhenLocked;
        GlassChoice.IsChecked = _settings.UseGlass;
        SolidChoice.IsChecked = !_settings.UseGlass;
        TransparencySlider.Value = _settings.Transparency;
        TransparencySlider.IsEnabled = _settings.UseGlass;
        TransparencyText.Text = $"{_settings.Transparency:0}%";
        GlowBox.IsChecked = _settings.AmbientGlow;
        SpinBox.IsChecked = _settings.SpinFans;
        PopBox.IsChecked = _settings.PopOnHover;
        InputBox.IsChecked = _settings.ShowInput;
        _isShowingSettings = false;
    }

    private void ApplyAppearance()
    {
        Glass.Apply(this, _settings);
        Root.Background = Glass.TintFor(_settings);
        _main.ApplyAppearance();
    }

    private void Start_Changed(object sender, RoutedEventArgs e)
    {
        if (_isShowingSettings) return;
        AppSettings.StartWithWindows = StartBox.IsChecked == true;
        HiddenBox.IsEnabled = StartBox.IsChecked == true;
    }

    private void Option_Changed(object sender, RoutedEventArgs e)
    {
        if (_isShowingSettings) return;
        _settings.StartHidden = HiddenBox.IsChecked == true;
        _settings.KeepRunningWhenClosed = KeepRunningBox.IsChecked == true;
        _settings.LightsOffOnExit = OffOnExitBox.IsChecked == true;
        _settings.RestoreLighting = RestoreBox.IsChecked == true;
        _settings.FadeLights = FadeBox.IsChecked == true;
        _settings.LightsOffWhenLocked = LockBox.IsChecked == true;
        _settings.SpinFans = SpinBox.IsChecked == true;
        _settings.PopOnHover = PopBox.IsChecked == true;
        _settings.ShowInput = InputBox.IsChecked == true;
        _settings.Save();
        _main.ApplyAppearance();
    }

    private void Look_Changed(object sender, RoutedEventArgs e)
    {
        if (_isShowingSettings) return;
        _settings.UseGlass = GlassChoice.IsChecked == true;
        _settings.AmbientGlow = GlowBox.IsChecked == true;
        TransparencySlider.IsEnabled = _settings.UseGlass;
        _settings.Save();
        ApplyAppearance();
    }

    private void Transparency_ValueChanged(object sender, RoutedPropertyChangedEventArgs<double> e)
    {
        if (_isShowingSettings) return;
        _settings.Transparency = e.NewValue;
        TransparencyText.Text = $"{e.NewValue:0}%";
        ApplyAppearance();
    }

    // Puts these options back to how they came. Your lighting is kept.
    private void Reset_Click(object sender, RoutedEventArgs e)
    {
        var fresh = new AppSettings();
        AppSettings.StartWithWindows = false;
        _settings.StartHidden = fresh.StartHidden;
        _settings.KeepRunningWhenClosed = fresh.KeepRunningWhenClosed;
        _settings.LightsOffOnExit = fresh.LightsOffOnExit;
        _settings.RestoreLighting = fresh.RestoreLighting;
        _settings.FadeLights = fresh.FadeLights;
        _settings.LightsOffWhenLocked = fresh.LightsOffWhenLocked;
        _settings.UseGlass = fresh.UseGlass;
        _settings.Transparency = fresh.Transparency;
        _settings.AmbientGlow = fresh.AmbientGlow;
        _settings.SpinFans = fresh.SpinFans;
        _settings.PopOnHover = fresh.PopOnHover;
        _settings.ShowInput = fresh.ShowInput;
        _settings.Save();
        ShowSettings();
        ApplyAppearance();
    }

    private void Exit_Click(object sender, RoutedEventArgs e)
    {
        Close();
        _app.Quit();
    }

    private void Close_Click(object sender, RoutedEventArgs e) => Close();
}
