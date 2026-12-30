using System.Windows;
using Forms = System.Windows.Forms;

namespace Glowpane;

/// <summary>The small icon near the clock, with its right-click menu.</summary>
public sealed class TrayIcon : IDisposable
{
    private readonly Forms.NotifyIcon _icon;
    private readonly Forms.ToolStripMenuItem _lightsItem;

    public TrayIcon(Action open, Action<bool> setLightsOff, Action exit)
    {
        _lightsItem = new Forms.ToolStripMenuItem("Lights off") { CheckOnClick = true };
        _lightsItem.Click += (_, _) => setLightsOff(_lightsItem.Checked);

        var menu = new Forms.ContextMenuStrip();
        menu.Items.Add("Open Glowpane", null, (_, _) => open());
        menu.Items.Add(_lightsItem);
        menu.Items.Add(new Forms.ToolStripSeparator());
        menu.Items.Add("Exit", null, (_, _) => exit());

        using var file = Application.GetResourceStream(new Uri("pack://application:,,,/Assets/logo.ico")).Stream;
        _icon = new Forms.NotifyIcon
        {
            Icon = new System.Drawing.Icon(file, Forms.SystemInformation.SmallIconSize),
            Text = "Glowpane",
            ContextMenuStrip = menu,
            Visible = true,
        };
        _icon.MouseClick += (_, e) => { if (e.Button == Forms.MouseButtons.Left) open(); };
    }

    public void ShowTip(string title, string text) => _icon.ShowBalloonTip(5000, title, text, Forms.ToolTipIcon.None);

    public void Dispose()
    {
        _icon.Visible = false;
        _icon.Dispose();
    }
}
