using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Media;

namespace Glowpane;

/// <summary>Where you say how many lights are plugged into each fan header.</summary>
public partial class HeaderWindow : Window
{
    private const int UsualMost = 120;

    private readonly LightDevice _device;
    private readonly LightEngine _engine;
    private readonly List<(LightZone Zone, SmoothSlider Slider)> _sliders = [];
    private readonly Dictionary<int, int> _applied = [];

    public HeaderWindow(LightDevice device, LightEngine engine, AppSettings settings)
    {
        _device = device;
        _engine = engine;
        InitializeComponent();
        foreach (var zone in device.Zones.Where(z => z.CanResize)) AddRow(zone);
        SourceInitialized += (_, _) =>
        {
            Glass.Apply(this, settings);
            Root.Background = Glass.TintFor(settings);
        };
    }

    private void AddRow(LightZone zone)
    {
        _applied[zone.Index] = zone.LightCount;
        var name = new TextBlock
        {
            Text = zone.Name.Replace("Addressable RGB ", ""), // "Addressable RGB Header 1" is a mouthful
            Width = 120, VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis,
            Foreground = (Brush)FindResource("TextSoft"),
        };
        var number = new TextBlock { Width = 62, TextAlignment = TextAlignment.Right, VerticalAlignment = VerticalAlignment.Center };
        var slider = new SmoothSlider
        {
            Minimum = zone.Min, Maximum = Math.Max(zone.LightCount, Math.Min(zone.Max, UsualMost)),
            SmallChange = 1, LargeChange = 10,
        };
        AutomationProperties.SetName(slider, zone.Name);
        void ShowNumber() => number.Text = slider.Value < 1 ? "Empty" : $"{slider.Value:0} lights";
        slider.ValueChanged += (_, _) => ShowNumber();
        slider.Settled += () => Apply(zone, slider);
        slider.Value = zone.LightCount;
        ShowNumber();

        DockPanel.SetDock(number, Dock.Right);
        var row = new DockPanel { Height = 34 };
        row.Children.Add(name);
        row.Children.Add(number);
        row.Children.Add(slider);
        Rows.Children.Add(row);
        _sliders.Add((zone, slider));
    }

    private void Apply(LightZone zone, SmoothSlider slider)
    {
        int count = (int)Math.Round(slider.Value);
        if (_applied[zone.Index] == count) return;
        _applied[zone.Index] = count;
        _engine.SetLightCount(_device, zone, count);
    }

    private void UseSixty_Click(object sender, RoutedEventArgs e)
    {
        foreach (var (zone, slider) in _sliders)
        {
            slider.Value = 60;
            Apply(zone, slider);
        }
    }

    private void Done_Click(object sender, RoutedEventArgs e) => Close();
}
