using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Media.Animation;

namespace Glowpane;

/// <summary>One device on the main window: its picture, its name, and whether you're changing it.</summary>
public partial class DeviceCard : UserControl
{
    private readonly AppSettings _settings;

    public DeviceCard(LightDevice device, bool isIncluded, AppSettings settings, LiveInput input)
    {
        InitializeComponent();
        Device = device;
        _settings = settings;
        Preview.Device = device;
        Preview.Input = input;

        string title = TitleOf(device);
        TitleText.Text = title;
        AutomationProperties.SetName(Toggle, title);
        SetUpButton.Visibility = device.HasHeaders ? Visibility.Visible : Visibility.Collapsed;
        AutomationProperties.SetName(SetUpButton, $"Set up {title}");

        Toggle.IsEnabled = device.LightCount > 0;
        Toggle.IsChecked = Toggle.IsEnabled && isIncluded;
        Toggle.Checked += (_, _) => IncludedChanged?.Invoke();
        Toggle.Unchecked += (_, _) => IncludedChanged?.Invoke();
        Refresh(lightsOff: false, seconds: 0);
    }

    /// <summary>Runs when the card is clicked on or off.</summary>
    public event Action? IncludedChanged;
    public event Action<LightDevice>? SetUpClicked;

    public LightDevice Device { get; }
    public bool IsWide => Device.Kind == DeviceKind.Keyboard;
    public bool IsIncluded => Toggle.IsChecked == true;

    public Color ColorAt(double x, double y) => Preview.ColorAt(x, y);

    /// <summary>Draws the next frame of the picture and updates the words under it.</summary>
    public void Refresh(bool lightsOff, double seconds)
    {
        bool cantShow = Device.Look is { } look && !Device.CanShow(look.Effect);
        NameText.Text = Device.LightCount == 0 ? "Not set up yet" : Device.Name;
        CountText.Text = Device.LightCount == 0 ? ""
            : cantShow ? "Solid color only"
            : Device.LightCount == 1 ? "1 light" : $"{Device.LightCount} lights";

        // Under the cursor, the device pops out and leans towards it. Pressing pushes it halfway back in.
        double pop = 0;
        Vector lean = default;
        if (_settings.PopOnHover && Toggle.IsMouseOver && Toggle.ActualWidth > 0)
        {
            pop = Toggle.IsPressed ? .5 : 1;
            var at = Mouse.GetPosition(Toggle);
            lean = new Vector(at.X / Toggle.ActualWidth * 2 - 1, at.Y / Toggle.ActualHeight * 2 - 1);
        }
        Preview.LightsOff = lightsOff;
        Preview.Advance(seconds, pop, lean, _settings.SpinFans);
        Panel.SetZIndex(this, Preview.IsPopped ? 1 : 0); // draw it over the cards next to it
    }

    /// <summary>Slides a newly found device into place.</summary>
    public void Arrive(int position)
    {
        var wait = TimeSpan.FromMilliseconds(position * 55);
        var time = TimeSpan.FromMilliseconds(320);
        var ease = new CubicEase { EasingMode = EasingMode.EaseOut };
        var move = new TranslateTransform(0, 18);
        RenderTransform = move;
        Opacity = 0;
        BeginAnimation(OpacityProperty, new DoubleAnimation(0, 1, time) { BeginTime = wait, EasingFunction = ease });
        move.BeginAnimation(TranslateTransform.YProperty, new DoubleAnimation(18, 0, time) { BeginTime = wait, EasingFunction = ease });
    }

    private void SetUp_Click(object sender, RoutedEventArgs e) => SetUpClicked?.Invoke(Device);

    private static string TitleOf(LightDevice device) => device.Kind switch
    {
        DeviceKind.Motherboard => device.HasHeaders ? "Fans" : "Motherboard",
        DeviceKind.GraphicsCard => "Graphics card",
        DeviceKind.LedStrip => "Light strip",
        DeviceKind.MouseMat => "Mouse pad",
        DeviceKind.HeadsetStand => "Headset stand",
        DeviceKind.Virtual or DeviceKind.Accessory or DeviceKind.Other => "Device",
        _ => device.Kind.ToString(),
    };
}
