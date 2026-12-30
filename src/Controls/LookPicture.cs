using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace Glowpane;

/// <summary>
/// The small moving picture on an effect or scene button. It works out a few hundred soft spots of light and
/// lets Windows blend them together.
/// </summary>
public sealed class LookPicture : FrameworkElement
{
    private const int Across = 36, Down = 20;

    private static readonly Brush NameShade = MakeNameShade();

    private readonly WriteableBitmap _light = new(Across, Down, 96, 96, PixelFormats.Bgr32, null);
    private readonly int[] _spots = new int[Across * Down];
    private double _time = 3, _waited;
    private Look _plain = Look.Off; // the same look, but just its colors

    public LookPicture()
    {
        RenderOptions.SetBitmapScalingMode(this, BitmapScalingMode.Linear);
        IsHitTestVisible = false;
    }

    public Look Look { get; set; } = Look.Off;

    /// <summary>The name of a drawing from SceneArt.cs to put in front, or null for none.</summary>
    public string? Art { get; init; }

    /// <summary>Moves the light along. The picture on screen updates by itself.</summary>
    public void Advance(double seconds)
    {
        // 30 times a second is smooth enough for something this small.
        _waited += seconds;
        if (_waited < .03) return;
        _time += _waited * Effects.RateOf(Look);
        _waited = 0;
        _plain = Look with { Effect = EffectKind.Solid };
        for (int row = 0; row < Down; row++)
        {
            for (int column = 0; column < Across; column++)
            {
                var c = SpotAt((column + .5) / Across, (row + .5) / Down);
                _spots[row * Across + column] = c.R << 16 | c.G << 8 | c.B;
            }
        }
        _light.WritePixels(new Int32Rect(0, 0, Across, Down), _spots, Across * 4, 0);
    }

    private Rgb SpotAt(double x, double y)
    {
        switch (Look.Effect)
        {
            case EffectKind.Twinkle:
            {
                // A few round sparkles, a little out of line, instead of hundreds of tiny ones.
                const int starsAcross = 5, starsDown = 3;
                double column = Math.Floor(x * starsAcross), row = Math.Floor(y * starsDown);
                double shiftX = Math.Sin(column * 5.1 + row * 9.7) * .16, shiftY = Math.Sin(column * 7.3 + row * 3.1) * .16;
                double starX = (column + .5 + shiftX) / starsAcross, starY = (row + .5 + shiftY) / starsDown;
                double far = Math.Pow((x - starX) * starsAcross * 2, 2) + Math.Pow((y - starY) * starsDown * 2, 2);
                var star = ColorMath.Dim(Effects.At(Look, starX, starY, _time), Math.Exp(-far * 3.2));
                var sky = ColorMath.Dim(Effects.At(_plain, x, y, 0), .24);
                return new Rgb(Math.Max(star.R, sky.R), Math.Max(star.G, sky.G), Math.Max(star.B, sky.B));
            }
            case EffectKind.Comet:
            {
                // A bright head with a tail that gets thinner behind it.
                const double length = .9;
                double behind = _time * .45 % 1.6 - x;
                double left = Math.Clamp(1 - behind / length, 0, 1); // 1 at the head, 0 at the end of the tail
                double along = behind < 0 ? Math.Exp(-Math.Pow(behind / .045, 2)) : Math.Pow(left, 1.6);
                double glow = along * Math.Exp(-Math.Pow((y - .38) / (.05 + .11 * left), 2));
                var color = ColorMath.Dim(Effects.At(_plain, x, y, 0), .07 + .93 * glow);
                return ColorMath.Mix(color, Colors.White, .55 * Math.Pow(glow, 5));
            }
            case EffectKind.Fire or EffectKind.Rainbow or EffectKind.Aurora:
                return Effects.At(Look, x, y, _time);
            default:
                // Plain colors get a soft glow, so they look like light and not like paint.
                double edge = Math.Pow(x - .5, 2) + Math.Pow(y - .4, 2);
                return ColorMath.Dim(Effects.At(Look, x, y, _time), 1 - edge * .9);
        }
    }

    protected override void OnRender(DrawingContext dc)
    {
        var frame = new Rect(0, 0, ActualWidth, ActualHeight);
        dc.PushClip(new RectangleGeometry(frame, 6, 6));
        dc.DrawImage(_light, frame);
        SceneArt.Draw(dc, Art, frame);
        dc.DrawRectangle(NameShade, null, frame);
        dc.Pop();
    }

    // Darker at the bottom, so the name can be read on any color.
    private static Brush MakeNameShade()
    {
        var shade = new LinearGradientBrush(new GradientStopCollection
        {
            new(Color.FromArgb(0, 0, 0, 0), .3),
            new(Color.FromArgb(0xC4, 0, 0, 0), 1),
        }, 90);
        shade.Freeze();
        return shade;
    }
}
