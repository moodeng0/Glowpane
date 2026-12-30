using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;

namespace Glowpane;

/// <summary>Asks Windows 11 to put real blurred glass behind a window.</summary>
public static class Glass
{
    private const int DarkMode = 20;
    private const int CornerStyle = 33;
    private const int BackdropStyle = 38;

    // Blurred glass arrived in this version of Windows 11. Older versions get the solid look.
    private static readonly bool IsSupported = OperatingSystem.IsWindowsVersionAtLeast(10, 0, 22621);

    public static void Apply(Window window, AppSettings settings)
    {
        var handle = new WindowInteropHelper(window).Handle;

        // Let the glass show through instead of painting black behind the window.
        if (HwndSource.FromHwnd(handle)?.CompositionTarget is { } target)
            target.BackgroundColor = Colors.Transparent;

        Set(handle, DarkMode, 1);
        Set(handle, CornerStyle, 2);                                // 2 = rounded
        Set(handle, BackdropStyle, UsesGlass(settings) ? 3 : 1);    // 3 = strong blur, 1 = none

        // Windows draws its own minimize/maximize/close buttons on the glass.
        // Turn those off, because MainWindow.xaml has ours.
        long style = GetWindowLongPtr(handle, StyleSetting);
        SetWindowLongPtr(handle, StyleSetting, (nint)(style & ~BuiltInButtons));
    }

    /// <summary>The dark layer on top of the glass. More transparency makes it thinner.</summary>
    public static Brush TintFor(AppSettings settings)
    {
        double thickness = UsesGlass(settings) ? .97 - settings.Transparency / 100 * .52 : 1;
        var brush = new SolidColorBrush(Color.FromArgb(ColorMath.ToByte(thickness), 0x13, 0x10, 0x14));
        brush.Freeze();
        return brush;
    }

    private static bool UsesGlass(AppSettings settings) => IsSupported && settings.UseGlass;

    private const int StyleSetting = -16;
    private const long BuiltInButtons = 0x80000;

    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")]
    private static extern nint GetWindowLongPtr(IntPtr handle, int setting);

    [DllImport("user32.dll", EntryPoint = "SetWindowLongPtrW")]
    private static extern nint SetWindowLongPtr(IntPtr handle, int setting, nint value);

    private static void Set(IntPtr handle, int setting, int value) =>
        DwmSetWindowAttribute(handle, setting, ref value, sizeof(int));

    [DllImport("dwmapi.dll")]
    private static extern int DwmSetWindowAttribute(IntPtr handle, int setting, ref int value, int size);
}
