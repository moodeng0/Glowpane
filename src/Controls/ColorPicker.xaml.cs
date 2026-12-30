using System.Globalization;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace Glowpane;

/// <summary>The square, rainbow strip, code box and quick colors.</summary>
public partial class ColorPicker : UserControl
{
    private static readonly (string Name, string Hex)[] QuickColors =
    [
        ("Red", "#FF0000"), ("Orange", "#FF5A00"), ("Yellow", "#FFC800"), ("Green", "#00FF3C"),
        ("Cyan", "#00E5FF"), ("Blue", "#0040FF"), ("Purple", "#9000FF"), ("White", "#FFFFFF"),
    ];

    // A color stored as hue (0-360), strength (0-1) and brightness (0-1).
    private double _hue, _strength = 1, _brightness = 1;

    public ColorPicker()
    {
        InitializeComponent();
        foreach (var (name, hex) in QuickColors)
        {
            var color = (Color)ColorConverter.ConvertFromString(hex);
            var button = new Button
            {
                Background = new SolidColorBrush(color),
                Style = (Style)FindResource("Swatch"),
                ToolTip = name,
            };
            AutomationProperties.SetName(button, name);
            button.Click += (_, _) => { SetColor(color); Announce(isFinal: true); };
            Swatches.Children.Add(button);
        }
        SetColor(Colors.Red);
    }

    /// <summary>Runs when a color is picked. The bool is false while still dragging.</summary>
    public event Action<Color, bool>? ColorPicked;

    public Color Color => ColorMath.FromHsv(_hue, _strength, _brightness);

    /// <summary>Moves the picker to a color without changing any lights.</summary>
    public void SetColor(Color c)
    {
        var (hue, strength, brightness) = ColorMath.ToHsv(c);
        if (strength > 0) _hue = hue; // grays have no hue, so keep the last one
        _strength = strength;
        _brightness = brightness;
        Refresh();
    }

    private void Announce(bool isFinal)
    {
        Refresh();
        ColorPicked?.Invoke(Color, isFinal);
    }

    private void Refresh()
    {
        PureHue.Color = ColorMath.FromHsv(_hue, 1, 1);
        Chosen.Color = Color;
        HexBox.Text = $"#{Color.R:X2}{Color.G:X2}{Color.B:X2}";
        MoveThumbs(this, null);
    }

    private void MoveThumbs(object sender, SizeChangedEventArgs? e)
    {
        Canvas.SetLeft(SquareThumb, _strength * Square.ActualWidth - SquareThumb.Width / 2);
        Canvas.SetTop(SquareThumb, (1 - _brightness) * Square.ActualHeight - SquareThumb.Height / 2);
        Canvas.SetLeft(StripThumb, _hue / 360 * Strip.ActualWidth - StripThumb.Width / 2);
    }

    // ---- Mouse ----

    private void Square_MouseDown(object sender, MouseButtonEventArgs e)
    {
        Square.Focus();
        Square.CaptureMouse();
        PickFromSquare(e.GetPosition(Square));
    }

    private void Square_MouseMove(object sender, MouseEventArgs e)
    {
        if (Square.IsMouseCaptured) PickFromSquare(e.GetPosition(Square));
    }

    private void PickFromSquare(Point p)
    {
        _strength = Math.Clamp(p.X / Square.ActualWidth, 0, 1);
        _brightness = 1 - Math.Clamp(p.Y / Square.ActualHeight, 0, 1);
        Announce(isFinal: false);
    }

    private void Strip_MouseDown(object sender, MouseButtonEventArgs e)
    {
        Strip.Focus();
        Strip.CaptureMouse();
        PickFromStrip(e.GetPosition(Strip));
    }

    private void Strip_MouseMove(object sender, MouseEventArgs e)
    {
        if (Strip.IsMouseCaptured) PickFromStrip(e.GetPosition(Strip));
    }

    private void PickFromStrip(Point p)
    {
        _hue = Math.Clamp(p.X / Strip.ActualWidth, 0, 1) * 360;
        Announce(isFinal: false);
    }

    private void ReleaseMouse(object sender, MouseButtonEventArgs e) => ((UIElement)sender).ReleaseMouseCapture();

    private void FinishDrag(object sender, MouseEventArgs e) => Announce(isFinal: true);

    // ---- Keyboard ----

    private void Square_KeyDown(object sender, KeyEventArgs e)
    {
        switch (e.Key)
        {
            case Key.Left: _strength = Math.Max(0, _strength - .02); break;
            case Key.Right: _strength = Math.Min(1, _strength + .02); break;
            case Key.Up: _brightness = Math.Min(1, _brightness + .02); break;
            case Key.Down: _brightness = Math.Max(0, _brightness - .02); break;
            default: return;
        }
        e.Handled = true;
        Announce(isFinal: false);
    }

    private void Strip_KeyDown(object sender, KeyEventArgs e)
    {
        switch (e.Key)
        {
            case Key.Left: _hue = Math.Max(0, _hue - 3); break;
            case Key.Right: _hue = Math.Min(360, _hue + 3); break;
            default: return;
        }
        e.Handled = true;
        Announce(isFinal: false);
    }

    private void FinishKey(object sender, KeyEventArgs e)
    {
        if (e.Key is Key.Left or Key.Right or Key.Up or Key.Down) Announce(isFinal: true);
    }

    private void HexBox_KeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Enter) ApplyHex();
    }

    private void HexBox_Done(object sender, KeyboardFocusChangedEventArgs e) => ApplyHex();

    private void ApplyHex()
    {
        string text = HexBox.Text.Trim().TrimStart('#');
        if (text.Length == 6 && int.TryParse(text, NumberStyles.HexNumber, CultureInfo.InvariantCulture, out int value))
        {
            var typed = Color.FromRgb((byte)(value >> 16), (byte)(value >> 8), (byte)value);
            if (typed != Color)
            {
                SetColor(typed);
                Announce(isFinal: true);
            }
        }
        else
        {
            Refresh(); // Not a real color code, so put the old one back.
        }
    }
}
