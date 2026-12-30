using System.Windows;
using System.Windows.Media;

namespace Glowpane;

/// <summary>
/// Draws a small picture of a device, lit the same way as the real one. This half keeps track of the
/// movement. The drawings themselves are in DevicePictures.cs.
/// </summary>
public sealed partial class DevicePreview : FrameworkElement
{
    private double _pop, _fanSpeed, _fanAngle;
    private Vector _lean;

    public LightDevice? Device { get; set; }
    public LiveInput? Input { get; set; }
    public bool LightsOff { get; set; }

    /// <summary>True while the device is sticking out of its frame.</summary>
    public bool IsPopped => _pop > 0;

    private bool IsLit => Device is { LightCount: > 0, Look: not null } && !LightsOff;

    /// <summary>The color at a spot on the device right now. Both numbers go from 0 to 1.</summary>
    public Color ColorAt(double x, double y) =>
        IsLit ? Device!.ColorAt(x, y) : Colors.Black;

    /// <summary>Moves everything on by a moment and draws it again.</summary>
    /// <param name="pop">How far the device should stick out, from 0 to 1.</param>
    /// <param name="lean">Where the cursor is, from -1 to 1 each way, with 0 in the middle.</param>
    public void Advance(double seconds, double pop, Vector lean, bool spinFans)
    {
        _pop = Approach(_pop, pop, seconds * 12);
        _lean = new Vector(Approach(_lean.X, lean.X, seconds * 9), Approach(_lean.Y, lean.Y, seconds * 9));
        _fanSpeed = Approach(_fanSpeed, spinFans ? 1 : 0, seconds * 1.8); // fans take a moment to speed up and slow down
        _fanAngle = (_fanAngle + _fanSpeed * 290 * seconds) % 360;
        InvalidateVisual();
    }

    private static double Approach(double now, double target, double amount)
    {
        double next = target + (now - target) * Math.Exp(-amount);
        return Math.Abs(target - next) < .002 ? target : next;
    }

    protected override void OnRender(DrawingContext dc)
    {
        double w = ActualWidth, h = ActualHeight;
        if (Device is null || w < 40 || h < 40) return;

        dc.PushClip(new RectangleGeometry(new Rect(0, 0, w, h), 6, 6));
        dc.DrawRectangle(Backdrop, null, new Rect(0, 0, w, h));
        DrawGlow(dc, w, h);
        dc.Pop();

        // From here on there's no clip, so a popped device can reach past the edge of its frame.
        bool isKeyboard = Device.Kind is DeviceKind.Keyboard or DeviceKind.Keypad or DeviceKind.Laptop;
        double size = 1 + _pop * (isKeyboard ? .09 : .2);
        if (_pop > 0)
            dc.DrawEllipse(Shadow(_pop), null, new Point(w / 2, h * .9), w * (isKeyboard ? .46 : .3), h * .13);
        dc.PushTransform(new TranslateTransform(_lean.X * _pop * 7, _lean.Y * _pop * 5 - _pop * (isKeyboard ? 7 : 12)));
        dc.PushTransform(new ScaleTransform(size, size, w / 2, h / 2));
        switch (Device.Kind)
        {
            case DeviceKind.Keyboard or DeviceKind.Keypad or DeviceKind.Laptop: DrawKeyboard(dc, w, h); break;
            case DeviceKind.Mouse: DrawMouse(dc, w, h); break;
            case DeviceKind.Motherboard when !Device.HasHeaders: DrawMotherboard(dc, w, h); break;
            case DeviceKind.Motherboard or DeviceKind.Cooler or DeviceKind.Case: DrawFans(dc, w, h); break;
            case DeviceKind.Memory: DrawMemory(dc, w, h); break;
            case DeviceKind.GraphicsCard: DrawGraphicsCard(dc, w, h); break;
            case DeviceKind.Headset or DeviceKind.HeadsetStand: DrawHeadset(dc, w, h); break;
            case DeviceKind.MouseMat: DrawMouseMat(dc, w, h); break;
            default: DrawStrip(dc, w, h); break;
        }
        dc.Pop();
        dc.Pop();
    }
}
