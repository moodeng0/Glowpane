using System.Windows;
using System.Windows.Media;

namespace Glowpane;

/// <summary>The drawings for each kind of device. See DevicePreview.cs for the movement.</summary>
public sealed partial class DevicePreview
{
    private static readonly Color Dark = Color.FromRgb(0x39, 0x34, 0x3B);
    private static readonly Brush Unlit = Freeze(new SolidColorBrush(Dark));
    private static readonly Brush Body = Freeze(new LinearGradientBrush(Color.FromRgb(0x2E, 0x2A, 0x31), Color.FromRgb(0x17, 0x14, 0x19), 90));
    private static readonly Brush Hole = Freeze(new SolidColorBrush(Color.FromRgb(0x0D, 0x0B, 0x0E)));
    private static readonly Brush Cap = Freeze(new LinearGradientBrush(Color.FromArgb(0xB8, 0x2C, 0x28, 0x2F), Color.FromArgb(0xCC, 0x1A, 0x17, 0x1C), 90));
    private static readonly Brush Gold = Freeze(new SolidColorBrush(Color.FromRgb(0x9C, 0x84, 0x4E)));
    private static readonly Pen Outline = FrozenPen(Color.FromRgb(0x45, 0x3F, 0x48), 1);
    private static readonly Pen Seam = FrozenPen(Color.FromRgb(0x0F, 0x0D, 0x10), 1.4);
    private static readonly Pen Shine = FrozenPen(Color.FromArgb(0x30, 0xFF, 0xFF, 0xFF), 1);
    private static readonly Brush Backdrop = Freeze(new LinearGradientBrush(
        Color.FromRgb(0x24, 0x20, 0x26), Color.FromRgb(0x12, 0x10, 0x14), 90));

    // ---- Light ----

    private static bool IsDark(Color c) => c.R + c.G + c.B < 24;

    private Brush Light(double x, double y)
    {
        var color = ColorAt(x, y);
        return IsDark(color) ? Unlit : new SolidColorBrush(color);
    }

    private static Brush Shadow(double strength) =>
        new RadialGradientBrush(Color.FromArgb((byte)(170 * strength), 0, 0, 0), Color.FromArgb(0, 0, 0, 0));

    // Three soft blobs, so effects that move also move the light behind the device.
    private void DrawGlow(DrawingContext dc, double w, double h)
    {
        byte strength = (byte)(100 + 55 * _pop);
        for (int i = 0; i < 3; i++)
        {
            double x = .2 + i * .3;
            var color = ColorAt(x, .5);
            var glow = new RadialGradientBrush(Color.FromArgb(strength, color.R, color.G, color.B), Color.FromArgb(0, color.R, color.G, color.B));
            dc.DrawEllipse(glow, null, new Point(w * x, h * .55), w * .42, h * .85);
        }
    }

    // A frosted light bar, where the colors blend into each other.
    private void DrawBar(DrawingContext dc, Rect bar, int pieces, double? corners = null)
    {
        var colors = new GradientStopCollection(pieces);
        for (int i = 0; i < pieces; i++)
        {
            double x = (i + .5) / pieces;
            var color = ColorAt(x, .5);
            colors.Add(new GradientStop(IsDark(color) ? Dark : color, x));
        }
        double round = corners ?? Math.Min(bar.Width, bar.Height) * .45;
        dc.DrawRoundedRectangle(new LinearGradientBrush(colors, 0), null, bar, round, round);
        dc.DrawLine(Shine, new Point(bar.Left + round, bar.Top + 1), new Point(bar.Right - round, bar.Top + 1));
    }

    // ---- Keyboard ----

    private void DrawKeyboard(DrawingContext dc, double w, double h)
    {
        // Guess the size from the number of lights: compact, no number pad, or full size.
        // Keyboards with only a few big zones are nearly always full size.
        int lights = Device!.LightCount;
        bool hasArrows = lights is < 40 or >= 75, hasNumbers = lights is < 40 or >= 98;
        int first = hasArrows ? 0 : 1, rows = 6 - first; // small keyboards have no F keys
        double across = 15 + (hasArrows ? 3.25 : 0) + (hasNumbers ? 4.25 : 0);
        double unit = Math.Min(w * .86 / across, h * .76 / rows);
        double left = (w - unit * across) / 2, top = (h - unit * rows) / 2, pad = unit * .38;

        var body = new Rect(left - pad, top - pad, unit * across + pad * 2, unit * rows + pad * 2);
        dc.DrawRoundedRectangle(Body, Outline, body, 8, 8);
        dc.DrawLine(Shine, new Point(body.Left + 9, body.Top + 1.2), new Point(body.Right - 9, body.Top + 1.2));
        DrawKeys(KeyboardLayout.Main, 0);
        if (hasArrows) DrawKeys(KeyboardLayout.Arrows, 15.25);
        if (hasNumbers) DrawKeys(KeyboardLayout.Numbers, 18.5);

        void DrawKeys(KeySpot[][] layout, double start)
        {
            for (int row = first; row < 6; row++)
            {
                double at = start;
                foreach (var key in layout[row])
                {
                    if (!key.IsGap)
                        DrawKey(dc, key, new Rect(left + at * unit, top + (row - first) * unit, key.Width * unit, key.Rows * unit), unit,
                            ColorAt((at + key.Width / 2) / across, (row + .5) / 6));
                    at += key.Width;
                }
            }
        }
    }

    // Light shines out around a dark cap. Pressing a key pushes the cap down and floods it with light.
    private void DrawKey(DrawingContext dc, KeySpot key, Rect cell, double unit, Color color)
    {
        double level = Input?.LevelOf(key.Place) ?? 0, round = unit * .13;
        bool isDark = IsDark(color);
        var bright = isDark ? Color.FromRgb(0xD8, 0xD2, 0xD7) : color;

        if (level > 0)
        {
            var halo = cell;
            halo.Inflate(unit * .1 * level, unit * .1 * level);
            dc.DrawRoundedRectangle(new SolidColorBrush(Color.FromArgb((byte)(130 * level), bright.R, bright.G, bright.B)), null, halo, round * 1.8, round * 1.8);
        }
        dc.DrawRoundedRectangle(isDark ? Unlit : new SolidColorBrush(color), null,
            new Rect(cell.X + unit * .05, cell.Y + unit * .05, cell.Width - unit * .1, cell.Height - unit * .1), round, round);

        var cap = new Rect(cell.X + unit * .1, cell.Y + unit * (.08 + .07 * level), cell.Width - unit * .2, cell.Height - unit * .26);
        dc.DrawRoundedRectangle(Cap, null, cap, round, round);
        if (level > 0)
            dc.DrawRoundedRectangle(new SolidColorBrush(Color.FromArgb((byte)(225 * level), bright.R, bright.G, bright.B)), null, cap, round, round);

        if (LegendFor(key.Label, unit) is not { } legend) return;
        var ink = level > .5 ? Color.FromRgb(0x14, 0x11, 0x16) : isDark ? Color.FromRgb(0x8A, 0x83, 0x8B) : ColorMath.Mix(color, Colors.White, .45);
        dc.PushTransform(new TranslateTransform(cap.X + cap.Width / 2, cap.Y + cap.Height / 2));
        dc.DrawGlyphRun(new SolidColorBrush(ink), legend);
        dc.Pop();
    }

    // The letters are prepared once and kept until the picture changes size.
    private readonly Dictionary<string, GlyphRun?> _legends = [];
    private double _legendUnit;
    private static readonly GlyphTypeface? LegendFont =
        new Typeface(new FontFamily("Segoe UI"), FontStyles.Normal, FontWeights.SemiBold, FontStretches.Normal)
            .TryGetGlyphTypeface(out var font) ? font : null;

    private GlyphRun? LegendFor(string text, double unit)
    {
        if (text.Length == 0 || LegendFont is null) return null;
        if (unit != _legendUnit)
        {
            _legends.Clear();
            _legendUnit = unit;
        }
        if (!_legends.TryGetValue(text, out var legend))
            _legends[text] = legend = MakeLegend(text, unit * (text.Length == 1 ? .4 : .28));
        return legend;
    }

    private GlyphRun? MakeLegend(string text, double size)
    {
        var shapes = new ushort[text.Length];
        var widths = new double[text.Length];
        for (int i = 0; i < text.Length; i++)
        {
            if (!LegendFont!.CharacterToGlyphMap.TryGetValue(text[i], out shapes[i])) return null;
            widths[i] = LegendFont.AdvanceWidths[shapes[i]] * size;
        }
        return new GlyphRun(LegendFont, 0, false, size, (float)VisualTreeHelper.GetDpi(this).PixelsPerDip, shapes,
            new Point(-widths.Sum() / 2, size * .36), widths, null, null, null, null, null, null);
    }

    // ---- Mouse ----

    private void DrawMouse(DrawingContext dc, double w, double h)
    {
        double height = h * .78, width = height * .6, left = (w - width) / 2, top = (h - height) / 2, middle = w / 2;
        var slide = Input?.Slide ?? default;
        dc.PushTransform(new TranslateTransform(slide.X, slide.Y * .6));
        dc.PushTransform(new RotateTransform(slide.X * .7, middle, h * .7));

        // The lit strips are the same shape, a bit wider, peeking out from behind the body.
        var shape = MouseShape(new Rect(left, top, width, height));
        dc.DrawGeometry(Light(.5, .8), null, MouseShape(new Rect(left - 3.5, top + height * .1, width + 7, height * .87)));
        dc.DrawGeometry(Body, null, shape);

        dc.PushClip(shape);
        double split = top + height * .42;
        DrawPress(LiveInput.LeftButton, new Rect(left, top, width / 2, split - top));
        DrawPress(LiveInput.RightButton, new Rect(middle, top, width / 2, split - top));
        DrawPress(LiveInput.ForwardButton, new Rect(left, top + height * .45, width * .1, height * .11));
        DrawPress(LiveInput.BackButton, new Rect(left, top + height * .58, width * .1, height * .11));
        dc.DrawLine(Seam, new Point(middle, top), new Point(middle, split));
        dc.DrawLine(Seam, new Point(left, split), new Point(left + width, split));
        for (int i = 0; i < 2; i++)
            dc.DrawRoundedRectangle(null, Seam, new Rect(left - 4, top + height * (.45 + i * .13), width * .1 + 4, height * .11), 3, 3);
        dc.Pop();
        dc.DrawGeometry(null, Outline, shape);

        // The wheel, with ridges that roll when you scroll.
        double press = Input?.LevelOf(LiveInput.MiddleButton) ?? 0;
        var wheel = new Rect(middle - width * .07, top + height * .12, width * .14, height * .2);
        var socket = wheel;
        socket.Inflate(2.5, 2.5);
        dc.DrawRoundedRectangle(Hole, null, socket, socket.Width / 2, socket.Width / 2);
        dc.PushClip(new RectangleGeometry(wheel, wheel.Width / 2, wheel.Width / 2));
        dc.DrawRectangle(Light(.5, .2), null, wheel);
        double step = wheel.Height / 6, roll = (Input?.Wheel ?? 0) * step * 1.5 % step;
        for (int i = -1; i <= 7; i++)
        {
            double y = wheel.Top + i * step + roll;
            dc.DrawLine(Seam, new Point(wheel.Left, y), new Point(wheel.Right, y));
        }
        if (press > 0) dc.DrawRectangle(new SolidColorBrush(Color.FromArgb((byte)(190 * press), 255, 255, 255)), null, wheel);
        dc.Pop();
        dc.Pop();
        dc.Pop();

        void DrawPress(int button, Rect area)
        {
            double level = Input?.LevelOf(button) ?? 0;
            if (level <= 0) return;
            var color = ColorAt(.5, .3);
            if (IsDark(color)) color = Color.FromRgb(0xD8, 0xD2, 0xD7);
            dc.DrawRectangle(new LinearGradientBrush(Color.FromArgb((byte)(230 * level), color.R, color.G, color.B),
                Color.FromArgb((byte)(90 * level), color.R, color.G, color.B), 90), null, area);
        }
    }

    // Rounded at the front, a little narrower at the grip, wider at the palm.
    private static Geometry MouseShape(Rect r)
    {
        Point At(double x, double y) => new(r.X + r.Width * x, r.Y + r.Height * y);
        var shape = new StreamGeometry();
        using (var path = shape.Open())
        {
            path.BeginFigure(At(.5, 0), true, true);
            path.BezierTo(At(.82, 0), At(.95, .05), At(.96, .22), true, true);
            path.BezierTo(At(.97, .36), At(.92, .44), At(.94, .6), true, true);
            path.BezierTo(At(.99, .87), At(.8, 1), At(.5, 1), true, true);
            path.BezierTo(At(.2, 1), At(.01, .87), At(.06, .6), true, true);
            path.BezierTo(At(.08, .44), At(.03, .36), At(.04, .22), true, true);
            path.BezierTo(At(.05, .05), At(.18, 0), At(.5, 0), true, true);
        }
        shape.Freeze();
        return shape;
    }

    // ---- Fans ----

    private void DrawFans(DrawingContext dc, double w, double h)
    {
        // One fan for each header that's set up.
        int fans = Math.Clamp(Device!.Zones.Count(z => z.LightCount > 0), Device.LightCount > 0 ? 1 : 2, 3);
        double radius = Math.Min(h * .35, w * .84 / (fans * 2.24)), space = radius * 2.24;
        for (int i = 0; i < fans; i++)
        {
            var center = new Point(w / 2 + (i - (fans - 1) / 2.0) * space, h / 2);
            double side = radius * 1.06;
            dc.DrawRoundedRectangle(Body, Outline, new Rect(center.X - side, center.Y - side, side * 2, side * 2), radius * .26, radius * .26);
            for (int corner = 0; corner < 4; corner++)
                dc.DrawEllipse(Hole, null, new Point(center.X + side * (corner % 2 == 0 ? -.86 : .86), center.Y + side * (corner < 2 ? -.86 : .86)),
                    radius * .055, radius * .055);
            DrawFan(dc, center, radius * .94, 0, 1);
        }
    }

    // One curved blade pointing up, for a fan that is 1 wide from the middle to the edge.
    private static readonly Geometry Blade = Freeze(Geometry.Parse("M-.1,-.2 C-.16,-.45 -.1,-.7 .06,-.88 C.2,-.88 .34,-.84 .45,-.76 C.28,-.6 .2,-.42 .16,-.18 Z"));

    // "from" and "span" say which part of the strip the ring of lights shows.
    private void DrawFan(DrawingContext dc, Point center, double radius, double from, double span)
    {
        dc.DrawEllipse(Hole, null, center, radius, radius);

        // The blades are frosted, so they pick up some of the light around them.
        var tint = ColorAt(from + span * .5, .5);
        var blade = new SolidColorBrush(IsDark(tint) ? Dark : ColorMath.Mix(Dark, tint, .22));
        dc.PushTransform(new TranslateTransform(center.X, center.Y));
        dc.PushTransform(new ScaleTransform(radius, radius));
        for (int i = 0; i < 9; i++)
        {
            dc.PushTransform(new RotateTransform(_fanAngle + i * 40));
            dc.DrawGeometry(blade, null, Blade);
            dc.Pop();
        }
        dc.Pop();
        dc.Pop();
        dc.DrawEllipse(Body, Outline, center, radius * .27, radius * .27);

        const int pieces = 30;
        double thick = Math.Max(2.5, radius * .1);
        for (int i = 0; i < pieces; i++)
        {
            double start = i * Math.Tau / pieces, end = (i + 1.1) * Math.Tau / pieces;
            var color = ColorAt(from + span * (i + .5) / pieces, .5);
            var a = new Point(center.X + radius * Math.Sin(start), center.Y - radius * Math.Cos(start));
            var b = new Point(center.X + radius * Math.Sin(end), center.Y - radius * Math.Cos(end));
            if (!IsDark(color))
                dc.DrawLine(new Pen(new SolidColorBrush(Color.FromArgb(70, color.R, color.G, color.B)), thick * 2.6), a, b);
            dc.DrawLine(new Pen(IsDark(color) ? Unlit : new SolidColorBrush(color), thick), a, b);
        }
    }

    // ---- Everything else ----

    private void DrawMemory(DrawingContext dc, double w, double h)
    {
        double width = w * .78, height = Math.Min(h * .44, width * .3), left = (w - width) / 2, top = (h - height) / 2;
        for (int i = 0; i < 30; i++)
            if (i != 16) // the notch that stops you putting it in backwards
                dc.DrawRectangle(Gold, null, new Rect(left + width * (.04 + i * .0308), top + height - 2, width * .02, height * .13));

        // The metal cover, with cut corners and a few angled lines.
        var cover = new StreamGeometry();
        using (var path = cover.Open())
        {
            path.BeginFigure(new Point(left, top + height * .16), true, true);
            path.PolyLineTo([new(left + width, top + height * .16), new(left + width, top + height * .78), new(left + width * .97, top + height),
                             new(left + width * .03, top + height), new(left, top + height * .78)], true, true);
        }
        dc.DrawGeometry(Body, Outline, cover);
        for (int i = 0; i < 3; i++)
        {
            double x = left + width * (.66 + i * .07);
            dc.DrawLine(Shine, new Point(x + width * .05, top + height * .34), new Point(x, top + height * .84));
        }
        dc.DrawRoundedRectangle(Hole, null, new Rect(left + width * .06, top + height * .46, width * .3, height * .2), 2, 2);
        DrawBar(dc, new Rect(left + 3, top - height * .12, width - 6, height * .32), Math.Clamp(Device!.LightCount, 4, 16));
    }

    private void DrawGraphicsCard(DrawingContext dc, double w, double h)
    {
        double width = w * .8, height = Math.Min(h * .58, width * .4), left = (w - width) / 2, top = (h - height) / 2;
        dc.DrawRectangle(Gold, null, new Rect(left + width * .16, top + height - 2, width * .42, height * .08));
        dc.DrawRoundedRectangle(Body, Outline, new Rect(left, top, width, height), 7, 7);
        for (int i = 0; i < 2; i++)
            DrawFan(dc, new Point(left + width * (.27 + i * .46), top + height * .57), height * .34, i * .5, .5);
        DrawBar(dc, new Rect(left + width * .06, top + height * .05, width * .88, height * .09), 16);
    }

    private void DrawMotherboard(DrawingContext dc, double w, double h)
    {
        double height = h * .8, width = height * .92, left = (w - width) / 2, top = (h - height) / 2;
        Rect Part(double x, double y, double across, double down) => new(left + width * x, top + height * y, width * across, height * down);
        dc.DrawRoundedRectangle(Body, Outline, new Rect(left, top, width, height), 5, 5);
        dc.DrawRoundedRectangle(Hole, Outline, Part(.3, .16, .26, .26), 3, 3);          // processor
        for (int i = 0; i < 4; i++) dc.DrawRectangle(Hole, Outline, Part(.66 + i * .06, .1, .03, .42)); // memory slots
        for (int i = 0; i < 2; i++) dc.DrawRoundedRectangle(Hole, Outline, Part(.12, .6 + i * .16, .5, .05), 1, 1); // card slots
        dc.DrawRoundedRectangle(Light(.5, .5), null, Part(.7, .64, .2, .22), 4, 4);
        DrawBar(dc, Part(.05, .06, .16, .46), 6);
    }

    private void DrawHeadset(DrawingContext dc, double w, double h)
    {
        double size = Math.Min(h * .31, w * .24), middle = w / 2, y = h * .56;
        var band = new StreamGeometry();
        using (var path = band.Open())
        {
            path.BeginFigure(new Point(middle - size, y), false, false);
            path.ArcTo(new Point(middle + size, y), new Size(size, size * 1.05), 0, false, SweepDirection.Clockwise, true, false);
        }
        dc.DrawGeometry(null, new Pen(Unlit, size * .17), band);
        dc.DrawGeometry(null, Shine, band);
        for (int side = -1; side <= 1; side += 2)
        {
            var center = new Point(middle + side * size, y + size * .3);
            dc.DrawRoundedRectangle(Body, Outline, new Rect(center.X - size * .32, center.Y - size * .52, size * .64, size * 1.04), size * .28, size * .28);
            dc.DrawEllipse(null, new Pen(Light(side < 0 ? .25 : .75, .5), size * .07), center, size * .17, size * .31);
        }
    }

    private void DrawMouseMat(DrawingContext dc, double w, double h)
    {
        double width = w * .76, height = h * .62, left = (w - width) / 2, top = (h - height) / 2;
        DrawBar(dc, new Rect(left - 3, top - 3, width + 6, height + 6), 20, corners: 12);
        dc.DrawRoundedRectangle(Body, null, new Rect(left, top, width, height), 9, 9);
    }

    private void DrawStrip(DrawingContext dc, double w, double h)
    {
        int lights = Math.Clamp(Device!.LightCount, 1, 30);
        double left = w * .09, width = w * .82, step = width / lights, size = Math.Min(step * .62, 15), middle = h / 2;
        dc.DrawRoundedRectangle(Body, Outline, new Rect(left - 5, middle - size * .95 - 3, width + 10, size * 1.9 + 6), 6, 6);
        for (int i = 0; i < lights; i++)
        {
            var center = new Point(left + step * (i + .5), middle);
            var color = ColorAt((i + .5) / lights, .5);
            if (!IsDark(color))
                dc.DrawEllipse(new RadialGradientBrush(Color.FromArgb(150, color.R, color.G, color.B), Color.FromArgb(0, color.R, color.G, color.B)),
                    null, center, size * 1.7, size * 1.7);
            dc.DrawRoundedRectangle(Light((i + .5) / lights, .5), null, new Rect(center.X - size / 2, middle - size / 2, size, size), size * .25, size * .25);
        }
    }

    private static T Freeze<T>(T item) where T : Freezable
    {
        item.Freeze();
        return item;
    }

    private static Pen FrozenPen(Color color, double width) => Freeze(new Pen(new SolidColorBrush(color), width));
}
