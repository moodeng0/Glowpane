using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Threading;

namespace Glowpane;

/// <summary>One scene button. Your own scenes can also be renamed and deleted.</summary>
public partial class SceneTile : UserControl
{
    private readonly TextBlock _name;
    private readonly bool _isOwn;
    private bool _isAskingToDelete;
    private bool _isShowingCurrent; // true while we move the outline ourselves

    public SceneTile(Scene scene, bool isOwn)
    {
        InitializeComponent();
        Scene = scene;
        _isOwn = isOwn;
        Picture = new LookPicture { Look = scene.Look, Art = isOwn ? null : scene.Name };
        Choice.Content = PictureLabel.Put(Picture, scene.Name, out _name);
        ShowName(scene.Name);
        if (!isOwn) return;

        Choice.ToolTip = "Double-click to rename";
        MouseEnter += (_, _) => ShowDelete();
        MouseLeave += (_, _) => ShowDelete();
        IsKeyboardFocusWithinChanged += (_, _) => ShowDelete();
    }

    public event Action? Picked, Deleted;
    public event Action<string>? Renamed;

    public Scene Scene { get; }
    public LookPicture Picture { get; }

    public bool IsCurrent
    {
        set
        {
            _isShowingCurrent = true;
            Choice.IsChecked = value;
            _isShowingCurrent = false;
        }
    }

    private void Choice_Checked(object sender, RoutedEventArgs e)
    {
        if (!_isShowingCurrent) Picked?.Invoke();
    }

    private void Choice_KeyDown(object sender, KeyEventArgs e)
    {
        if (!_isOwn) return;
        if (e.Key == Key.F2) StartNaming();
        else if (e.Key == Key.Delete) Delete_Click(sender, e);
        else return;
        e.Handled = true;
    }

    // ---- Naming ----

    private void Choice_DoubleClick(object sender, MouseButtonEventArgs e)
    {
        if (_isOwn && e.ChangedButton == MouseButton.Left) StartNaming();
    }

    /// <summary>Lets you type a name right on the button.</summary>
    public void StartNaming()
    {
        NameBox.Text = _name.Text;
        NameBox.Visibility = Visibility.Visible;
        _name.Visibility = Visibility.Hidden;
        ShowDelete();
        // Wait until the click that started this is over, or it takes the cursor away again.
        Dispatcher.BeginInvoke(() =>
        {
            BringIntoView();
            NameBox.Focus();
            NameBox.SelectAll();
        }, DispatcherPriority.Background);
    }

    private void NameBox_KeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Escape) NameBox.Text = _name.Text;
        if (e.Key is not (Key.Enter or Key.Escape)) return;
        e.Handled = true;
        FinishNaming();
    }

    // Switching to another program for a moment doesn't count as being done.
    private void NameBox_Done(object sender, KeyboardFocusChangedEventArgs e)
    {
        if (e.NewFocus is not null) FinishNaming();
    }

    private void FinishNaming()
    {
        if (NameBox.Visibility != Visibility.Visible) return;
        NameBox.Visibility = Visibility.Collapsed;
        _name.Visibility = Visibility.Visible;
        ShowDelete();
        string name = NameBox.Text.Trim();
        if (name.Length == 0 || name == _name.Text) return;
        ShowName(name);
        Renamed?.Invoke(name);
    }

    private void ShowName(string name)
    {
        _name.Text = name;
        AutomationProperties.SetName(Choice, name);
        AutomationProperties.SetName(DeleteButton, $"Delete {name}");
    }

    // ---- Deleting. It takes two clicks, so a slip can't lose your scene. ----

    private void ShowDelete()
    {
        bool canDelete = (IsMouseOver || IsKeyboardFocusWithin) && NameBox.Visibility != Visibility.Visible;
        if (!canDelete) AskToDelete(false);
        DeleteButton.Visibility = canDelete ? Visibility.Visible : Visibility.Collapsed;
    }

    private void AskToDelete(bool ask)
    {
        _isAskingToDelete = ask;
        DeleteButton.Content = ask ? "Delete?" : "\u00D7";
    }

    private void Delete_Click(object sender, RoutedEventArgs e)
    {
        if (_isAskingToDelete) Deleted?.Invoke();
        else AskToDelete(true);
    }
}

/// <summary>Puts a name in the bottom corner of a picture.</summary>
public static class PictureLabel
{
    public static Grid Put(FrameworkElement picture, string text, out TextBlock name)
    {
        name = new TextBlock
        {
            Text = text, FontSize = 12, FontWeight = FontWeights.SemiBold, Margin = new Thickness(7, 0, 5, 4),
            VerticalAlignment = VerticalAlignment.Bottom, TextTrimming = TextTrimming.CharacterEllipsis, IsHitTestVisible = false,
        };
        return new Grid { Children = { picture, name } };
    }
}
