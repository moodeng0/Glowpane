using System.Windows;
using System.Windows.Interop;

namespace Glowpane;

/// <summary>
/// Notices key presses, clicks and mouse movement so the pictures can react to them.
/// Windows only sends these to Glowpane while its own window is in front, so it can't see what you
/// type anywhere else. Nothing is saved: each press is just a number that fades away.
/// </summary>
public sealed class LiveInput
{
    // Keys are known by their place on the keyboard (the "scan code"), so every language's layout works.
    // Mouse buttons use numbers no key has.
    public const int LeftButton = -1, RightButton = -2, MiddleButton = -3, BackButton = -4, ForwardButton = -5;

    private const int KeyDown = 0x100, KeyUp = 0x101, AltKeyDown = 0x104, AltKeyUp = 0x105, MouseMove = 0x200,
                      LeftDown = 0x201, LeftUp = 0x202, RightDown = 0x204, RightUp = 0x205,
                      MiddleDown = 0x207, MiddleUp = 0x208, WheelTurned = 0x20A, SideDown = 0x20B, SideUp = 0x20C;

    private readonly HashSet<int> _held = [];
    private readonly Dictionary<int, double> _levels = [];
    private Point? _lastPlace;
    private double _wheelTarget;
    private bool _isOn;

    public LiveInput() => ComponentDispatcher.ThreadFilterMessage += OnMessage;

    /// <summary>Switching this off forgets everything straight away.</summary>
    public bool IsOn
    {
        get => _isOn;
        set
        {
            _isOn = value;
            if (value) return;
            _held.Clear();
            _levels.Clear();
            Slide = default;
        }
    }

    /// <summary>How far the wheel has been turned, in clicks.</summary>
    public double Wheel { get; private set; }

    /// <summary>Which way the mouse is moving. It settles back to zero when you stop.</summary>
    public Vector Slide { get; private set; }

    /// <summary>1 while something is held down, fading to 0 after you let go.</summary>
    public double LevelOf(int key) => _levels.GetValueOrDefault(key);

    /// <summary>Lets go of everything. Needed when the window loses focus, because the key-up goes to another app.</summary>
    public void ReleaseAll()
    {
        _held.Clear();
        _lastPlace = null;
    }

    public void Advance(double seconds)
    {
        double fade = Math.Exp(-seconds * 9);
        foreach (int key in _levels.Keys.Where(k => !_held.Contains(k)).ToList())
        {
            _levels[key] *= fade;
            if (_levels[key] < .02) _levels.Remove(key);
        }
        Slide *= Math.Exp(-seconds * 6);
        Wheel += (_wheelTarget - Wheel) * (1 - Math.Exp(-seconds * 16));
    }

    private void OnMessage(ref MSG message, ref bool handled)
    {
        if (!_isOn) return;
        long details = message.lParam.ToInt64();
        switch (message.message)
        {
            case KeyDown or AltKeyDown: Press(KeyFrom(details)); break;
            case KeyUp or AltKeyUp: Press(KeyFrom(details)); Release(KeyFrom(details)); break; // Print Screen only sends "up"
            case LeftDown: Press(LeftButton); break;
            case LeftUp: Release(LeftButton); break;
            case RightDown: Press(RightButton); break;
            case RightUp: Release(RightButton); break;
            case MiddleDown: Press(MiddleButton); break;
            case MiddleUp: Release(MiddleButton); break;
            case SideDown: Press(SideButtonFrom(message.wParam)); break;
            case SideUp: Release(SideButtonFrom(message.wParam)); break;
            case WheelTurned: _wheelTarget -= (short)(message.wParam.ToInt64() >> 16) / 120.0; break;
            case MouseMove: MoveTo(new Point((short)details, (short)(details >> 16))); break;
        }
    }

    private void Press(int key)
    {
        _held.Add(key);
        _levels[key] = 1;
    }

    private void Release(int key) => _held.Remove(key);

    private void MoveTo(Point place)
    {
        if (_lastPlace is { } last)
        {
            var moved = Slide + (place - last) * .1;
            Slide = moved.Length > 14 ? moved * (14 / moved.Length) : moved;
        }
        _lastPlace = place;
    }

    // Bits 16 to 23 are the key's place. Bit 24 marks the "extra" keys, such as the arrows and right Ctrl.
    private static int KeyFrom(long details)
    {
        int place = (int)(details >> 16) & 0xFF;
        bool isExtra = (details & (1 << 24)) != 0 && place != 0x36; // right Shift is sometimes marked by mistake
        return isExtra ? 0xE000 | place : place;
    }

    private static int SideButtonFrom(IntPtr details) => (details.ToInt64() >> 16 & 0xFFFF) == 1 ? BackButton : ForwardButton;
}
