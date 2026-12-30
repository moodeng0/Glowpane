using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Media.Animation;

namespace Glowpane;

/// <summary>The installer window. It installs, updates and removes Glowpane.</summary>
public partial class SetupWindow : Window
{
    private enum Step { Ready, Working, Finished }

    private readonly bool _isRemoving;
    private Step _step;
    private CancellationTokenSource? _cancel; // null while there's nothing that can be cancelled
    private double _done;

    public SetupWindow(bool isRemoving)
    {
        _isRemoving = isRemoving;
        InitializeComponent();
        if (isRemoving)
        {
            Title = "Remove Glowpane";
            MainButton.IsDefault = false; // pressing Enter by accident shouldn't remove anything
        }
        StartBox.IsChecked = Installer.IsInstalled && AppSettings.StartWithWindows;
        DesktopBox.IsChecked = Installer.HasDesktopShortcut;
        ShowReady();

        SourceInitialized += (_, _) =>
        {
            var look = new AppSettings();
            Glass.Apply(this, look);
            Root.Background = Glass.TintFor(look);
        };
        Loaded += (_, _) => StartDrifting();
    }

    private bool WantsEngine => EngineSetup.IsNeeded && EverythingTab.IsChecked == true;

    // ---- What the window shows at each step ----

    private void ShowReady(string? problem = null)
    {
        _step = Step.Ready;
        Tabs.Visibility = !_isRemoving && EngineSetup.IsNeeded ? Visibility.Visible : Visibility.Hidden;
        Options.Visibility = _isRemoving ? Visibility.Collapsed : Visibility.Visible;
        SettingsBox.Visibility = _isRemoving ? Visibility.Visible : Visibility.Collapsed;
        ProgressLine.Visibility = Visibility.Hidden;
        CancelButton.Visibility = Visibility.Collapsed;
        MainButton.IsEnabled = true;

        if (_isRemoving)
        {
            SizeText.Text = "";
            BigText.Text = "Remove Glowpane?";
            NoteText.Text = problem ?? (EngineSetup.IsNeeded ? ""
                : "OpenRGB stays on your PC. If you don't need it, you can remove it in Windows Settings.");
            MainButton.Content = problem is null ? "Remove" : "Try Again";
            return;
        }

        BigText.Text = "8 Lighting Effects\nKeyboards & Mice\nFans & Light Strips\nHeadsets & Mouse Pads";
        SizeText.Text = $"{(Installer.AppSize + (WantsEngine ? EngineSetup.DownloadSize : 0)) / 1e6:0} MB";
        NoteText.Text = problem ?? (!EngineSetup.IsNeeded ? ""
            : WantsEngine ? "Also downloads OpenRGB, the free program that talks to your lights. Windows will ask for permission."
            : "Without OpenRGB, Glowpane can't find your lights. You can add it later from inside Glowpane.");
        MainButton.Content = problem is not null ? "Try Again"
            : !Installer.IsInstalled ? "Install"
            : Installer.InstalledVersion == Installer.Version ? "Reinstall" : "Update";
    }

    private void ShowWorking()
    {
        _step = Step.Working;
        Tabs.Visibility = Visibility.Hidden;
        Options.Visibility = SettingsBox.Visibility = Visibility.Collapsed;
        ProgressLine.Visibility = _isRemoving ? Visibility.Hidden : Visibility.Visible;
        ShowProgress(new(_isRemoving ? "Removing Glowpane…" : "Getting ready…", 0));
        CancelButton.Visibility = _isRemoving ? Visibility.Collapsed : Visibility.Visible;
        CancelButton.IsEnabled = true;
        MainButton.Content = _isRemoving ? "Removing…" : "Installing…";
        MainButton.IsEnabled = false;
    }

    private void ShowProgress(SetupProgress progress)
    {
        if (_step != Step.Working) return;
        NoteText.Text = progress.Text;
        _done = progress.Done;
        ProgressFill.Width = ProgressLine.ActualWidth * _done;
    }

    private void ShowFinished()
    {
        _step = Step.Finished;
        ProgressLine.Visibility = Visibility.Hidden;
        CancelButton.Visibility = Visibility.Collapsed;
        SizeText.Text = "";
        BigText.Text = _isRemoving ? "Glowpane is gone" : "You're all set";
        NoteText.Text = _isRemoving ? "Your lights keep whatever they show now."
            : "Close other lighting apps, such as SignalRGB or iCUE, so they don't fight over your lights.";
        MainButton.Content = _isRemoving ? "Close" : "Open Glowpane";
        MainButton.IsEnabled = true;
    }

    // ---- Doing the work ----

    private async void Main_Click(object sender, RoutedEventArgs e)
    {
        if (_step == Step.Ready)
        {
            await WorkAsync();
        }
        else if (_step == Step.Finished)
        {
            if (!_isRemoving) Installer.OpenApp();
            Close();
        }
    }

    private void Cancel_Click(object sender, RoutedEventArgs e)
    {
        CancelButton.IsEnabled = false;
        _cancel?.Cancel();
    }

    private async Task WorkAsync()
    {
        bool wantsEngine = WantsEngine;
        ShowWorking();
        try
        {
            if (_isRemoving) await Installer.RemoveAsync(SettingsBox.IsChecked == true);
            else await InstallAsync(wantsEngine);
            ShowFinished();
        }
        catch (OperationCanceledException)
        {
            ShowReady();
        }
        catch (SetupException ex)
        {
            ShowReady(ex.Message);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or COMException or Win32Exception)
        {
            ShowReady($"That didn't work: {ex.Message}");
        }
    }

    private async Task InstallAsync(bool wantsEngine)
    {
        using var cancel = _cancel = new CancellationTokenSource();
        try
        {
            // Copying the app is the first quarter of the line. Getting OpenRGB is the rest.
            double copyShare = wantsEngine ? .25 : 1;
            await Installer.InstallAsync(StartBox.IsChecked == true, DesktopBox.IsChecked == true,
                new Progress<SetupProgress>(p => ShowProgress(p with { Done = p.Done * copyShare })), cancel.Token);
            if (!wantsEngine) return;

            await EngineSetup.InstallAsync(new Progress<SetupProgress>(p =>
            {
                ShowProgress(p with { Done = copyShare + p.Done * (1 - copyShare) });
                if (p.Done >= .9) CancelButton.IsEnabled = false; // Windows is installing it now, so it's too late to cancel
            }), cancel.Token);
        }
        finally
        {
            _cancel = null;
        }
    }

    // ---- Window ----

    private void Tab_Changed(object sender, RoutedEventArgs e)
    {
        if (IsInitialized) ShowReady();
    }

    private void ProgressLine_SizeChanged(object sender, SizeChangedEventArgs e) =>
        ProgressFill.Width = ProgressLine.ActualWidth * _done;

    // The big logo floats around slowly, unless Windows is set to show fewer animations.
    private void StartDrifting()
    {
        if (!SystemParameters.ClientAreaAnimation) return;
        DoubleAnimation Sway(double distance, double seconds) => new(-distance, distance, TimeSpan.FromSeconds(seconds))
        {
            AutoReverse = true, RepeatBehavior = RepeatBehavior.Forever, EasingFunction = new SineEase { EasingMode = EasingMode.EaseInOut },
        };
        Drift.BeginAnimation(System.Windows.Media.TranslateTransform.XProperty, Sway(22, 9));
        Drift.BeginAnimation(System.Windows.Media.TranslateTransform.YProperty, Sway(12, 7));
    }

    private void Minimize_Click(object sender, RoutedEventArgs e) => WindowState = WindowState.Minimized;

    private void Close_Click(object sender, RoutedEventArgs e) => Close();

    protected override void OnClosing(CancelEventArgs e)
    {
        base.OnClosing(e);
        if (_step == Step.Working)
        {
            e.Cancel = true; // stop the work first, so nothing is left half done
            _cancel?.Cancel();
        }
        else if (_isRemoving && _step == Step.Finished)
        {
            Installer.DeleteAppAfterClosing();
        }
    }
}
