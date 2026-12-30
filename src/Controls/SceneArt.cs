using System.Windows;
using System.Windows.Media;

namespace Glowpane;

/// <summary>
/// The dark shapes in front of the light on each built-in scene's button. They're drawn on a sheet that is
/// 100 wide and 60 tall, then stretched to fit.
/// </summary>
public static class SceneArt
{
    private static readonly Dictionary<string, Drawing> Drawings = new()
    {
        ["Sunset"] = Sheet(dc =>
        {
            dc.DrawEllipse(Paint("#40FFE9B0"), null, new Point(64, 32), 19, 19);
            dc.DrawEllipse(Paint("#FFFFEFC4"), null, new Point(64, 32), 11, 11);
            dc.DrawRectangle(Paint("#D8260C26"), null, new Rect(0, 34, 100, 26));
            foreach (var (y, half) in new[] { (37.0, 10.0), (41.0, 7.0), (45.0, 4.0) })
                dc.DrawRoundedRectangle(Paint("#B8FFC98A"), null, new Rect(64 - half, y, half * 2, 1.5), .75, .75);
        }),
        ["Ocean"] = Sheet(dc =>
        {
            Fill(dc, "#70002A66", "M0,27 C12,20 22,20 34,27 S56,34 68,27 S90,20 100,26 V60 H0 Z");
            Fill(dc, "#A0001C4D", "M0,38 C10,32 20,31 30,37 S52,45 64,38 S88,31 100,38 V60 H0 Z");
            Fill(dc, "#D0000F30", "M0,48 C14,42 26,43 38,48 S62,54 74,48 S92,43 100,47 V60 H0 Z");
        }),
        ["Neon"] = Sheet(dc =>
        {
            Fill(dc, "#80180830", "M0,34 H10 V24 H22 V30 H34 V18 H44 V28 H58 V20 H70 V32 H80 V23 H92 V30 H100 V60 H0 Z");
            Fill(dc, "#F00A0414", "M0,44 H8 V36 H20 V46 H28 V26 H33 V21 H35 V26 H40 V42 H52 V34 H64 V45 H74 V30 H86 V40 H100 V60 H0 Z");
            foreach (var (x, y) in new[] { (11, 39), (15, 42), (30, 30), (36, 34), (30, 38), (55, 37), (60, 41), (77, 34), (82, 38), (77, 42), (94, 44) })
                dc.DrawRectangle(Paint((x + y) % 2 == 0 ? "#FFFF6FD8" : "#FF6FF2FF"), null, new Rect(x, y, 2, 2));
        }),
        ["Forest"] = Sheet(dc =>
        {
            Fill(dc, "#80021F10", "M0,40 L14,26 L26,36 L42,20 L60,37 L76,24 L100,40 V60 H0 Z");
            foreach (var (x, tall) in new[] { (6.0, 26.0), (19, 20), (32, 30), (47, 22), (62, 28), (76, 21), (91, 30) }) Tree(dc, x, tall);
            dc.DrawRectangle(Paint("#F0020F08"), null, new Rect(0, 54, 100, 6));
        }),
        ["Galaxy"] = Sheet(dc =>
        {
            foreach (var (x, y) in new[] { (9, 9), (22, 21), (35, 7), (48, 17), (91, 9), (87, 38), (14, 34), (41, 33) })
                dc.DrawEllipse(Paint("#D0FFFFFF"), null, new Point(x, y), .9, .9);
            dc.PushTransform(new RotateTransform(-18, 66, 26));
            dc.DrawEllipse(Paint("#FF1A0B33"), null, new Point(66, 26), 12, 12);
            dc.DrawEllipse(Paint("#50FFFFFF"), null, new Point(63, 22.5), 6, 5);
            dc.DrawGeometry(null, new Pen(Paint("#E8E3C8FF"), 2), Geometry.Parse("M54.5,23 C44,27 48,32 66,31 S88,24 77.5,21"));
            dc.Pop();
        }),
    };

    public static void Draw(DrawingContext dc, string? name, Rect frame)
    {
        if (name is null || !Drawings.TryGetValue(name, out var drawing)) return;
        dc.PushTransform(new ScaleTransform(frame.Width / 100, frame.Height / 60));
        dc.DrawDrawing(drawing);
        dc.Pop();
    }

    private static void Tree(DrawingContext dc, double x, double tall)
    {
        for (int part = 0; part < 3; part++)
        {
            double top = 56 - tall + part * tall * .24, half = 3.5 + part * 1.7;
            Fill(dc, "#F0020F08", FormattableString.Invariant($"M{x},{top} L{x + half},{top + tall * .42} H{x - half} Z"));
        }
    }

    private static void Fill(DrawingContext dc, string color, string shape) =>
        dc.DrawGeometry(Paint(color), null, Geometry.Parse(shape));

    private static SolidColorBrush Paint(string color) => new((Color)ColorConverter.ConvertFromString(color));

    private static Drawing Sheet(Action<DrawingContext> draw)
    {
        var sheet = new DrawingGroup();
        using (var dc = sheet.Open())
        {
            dc.PushClip(new RectangleGeometry(new Rect(0, 0, 100, 60)));
            draw(dc);
            dc.Pop();
        }
        sheet.Freeze();
        return sheet;
    }
}
