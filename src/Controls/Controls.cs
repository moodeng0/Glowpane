using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace Glowpane;

/// <summary>A slider you can grab anywhere, that also says when you've let go.</summary>
public sealed class SmoothSlider : Slider
{
    /// <summary>Runs once the mouse button or arrow key is released.</summary>
    public event Action? Settled;

    protected override void OnPreviewMouseLeftButtonDown(MouseButtonEventArgs e)
    {
        Focus();
        CaptureMouse();
        MoveTo(e.GetPosition(this).X);
        e.Handled = true;
    }

    protected override void OnPreviewMouseMove(MouseEventArgs e)
    {
        if (IsMouseCaptured) MoveTo(e.GetPosition(this).X);
    }

    protected override void OnPreviewMouseLeftButtonUp(MouseButtonEventArgs e) => ReleaseMouseCapture();

    protected override void OnLostMouseCapture(MouseEventArgs e) => Settled?.Invoke();

    protected override void OnKeyUp(KeyEventArgs e)
    {
        base.OnKeyUp(e);
        if (e.Key is Key.Left or Key.Right or Key.Up or Key.Down or Key.Home or Key.End or Key.PageUp or Key.PageDown)
            Settled?.Invoke();
    }

    private void MoveTo(double x)
    {
        const double knob = 14;
        double amount = Math.Clamp((x - knob / 2) / Math.Max(1, ActualWidth - knob), 0, 1);
        Value = Minimum + amount * (Maximum - Minimum);
    }
}

/// <summary>
/// A soft shadow around a rounded box. Put it behind the box, in the same place. It leaves the middle empty,
/// so see-through boxes don't turn dark.
/// </summary>
public sealed class SoftShadow : FrameworkElement
{
    private const double Corner = 6, Lower = 2.5;
    private const int Reach = 8;

    public SoftShadow()
    {
        IsHitTestVisible = false;
        CacheMode = new BitmapCache { SnapsToDevicePixels = true }; // it never changes, so draw it once and keep the picture
    }

    protected override void OnRender(DrawingContext dc)
    {
        var box = new Rect(0, 0, ActualWidth, ActualHeight);
        var around = box;
        around.Inflate(Reach + Lower, Reach + Lower);
        dc.PushClip(new CombinedGeometry(GeometryCombineMode.Exclude, new RectangleGeometry(around), new RectangleGeometry(box, Corner, Corner)));

        // Rings that get fainter the further out they are, a little lower than the box.
        box.Offset(0, Lower);
        dc.DrawRoundedRectangle(Shade(1), null, box, Corner, Corner);
        for (int i = 0; i < Reach; i++)
        {
            var ring = box;
            ring.Inflate(i + .5, i + .5);
            double left = 1 - (i + .5) / Reach;
            dc.DrawRoundedRectangle(null, new Pen(Shade(left * left), 1), ring, Corner + i, Corner + i);
        }
        dc.Pop();
    }

    private static SolidColorBrush Shade(double strength) => new(Color.FromArgb((byte)(150 * strength), 0, 0, 0));
}

/// <summary>
/// Lays out the device cards two across. Keyboards get a full row. Cards stretch to fill the
/// space, and when there are too many to fit, the list scrolls instead.
/// </summary>
public sealed class CardPanel : Panel
{
    private const double Gap = 16, WideMinimum = 250, NormalMinimum = 200;

    protected override Size MeasureOverride(Size available)
    {
        double width = double.IsInfinity(available.Width) ? 600 : available.Width;
        double height = 0;
        foreach (var row in Rows(width))
        {
            foreach (var (card, _, cardWidth) in row.Cards)
                card.Measure(new Size(cardWidth, row.IsWide ? WideMinimum : NormalMinimum));
            height += (height > 0 ? Gap : 0) + (row.IsWide ? WideMinimum : NormalMinimum);
        }
        return new Size(width, height);
    }

    protected override Size ArrangeOverride(Size final)
    {
        var rows = Rows(final.Width);
        double needed = rows.Sum(r => r.IsWide ? WideMinimum : NormalMinimum) + Gap * Math.Max(0, rows.Count - 1);
        double grow = Math.Max(1, (final.Height - Gap * Math.Max(0, rows.Count - 1)) /
                                  Math.Max(1, needed - Gap * Math.Max(0, rows.Count - 1)));
        double top = 0;
        foreach (var row in rows)
        {
            double height = (row.IsWide ? WideMinimum : NormalMinimum) * grow;
            foreach (var (card, left, width) in row.Cards)
                card.Arrange(new Rect(left, top, width, height));
            top += height + Gap;
        }
        return final;
    }

    private sealed record Row(bool IsWide, List<(UIElement Card, double Left, double Width)> Cards);

    private List<Row> Rows(double width)
    {
        double half = Math.Max(0, (width - Gap) / 2);
        var rows = new List<Row>();
        Row? open = null;
        foreach (UIElement card in InternalChildren)
        {
            if (card is DeviceCard { IsWide: true })
            {
                rows.Add(new Row(true, [(card, 0, width)]));
            }
            else if (open is null)
            {
                open = new Row(false, [(card, 0, half)]);
                rows.Add(open);
            }
            else
            {
                open.Cards.Add((card, half + Gap, half));
                open = null;
            }
        }
        // A single leftover card looks lost on its own, so let it fill the row.
        if (open is not null) open.Cards[0] = (open.Cards[0].Card, 0, width);
        return rows;
    }
}
