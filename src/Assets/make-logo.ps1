# Draws the Glowpane logo and saves it as logo.png and logo.ico next to this script.
# Run it again after changing a color or shape below.
Add-Type -AssemblyName PresentationCore, PresentationFramework, WindowsBase, System.Xaml

# A glowing square behind a clear pane of glass. Everything is drawn on a 256 x 256 grid.
function New-LogoDrawing([double]$pixels) {
    $small = $pixels -le 32
    $edge = if ($small) { 17 } else { 7 }      # thicker outline so tiny sizes stay readable
    $haze = if ($small) { 0 } else { .75 }     # skip the outer glow at tiny sizes
    [xml]$x = @"
<Canvas xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" Width="256" Height="256" ClipToBounds="True">
  <Canvas.Resources>
    <LinearGradientBrush x:Key="Light" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml" StartPoint="0,0" EndPoint="1,1">
      <GradientStop Color="#FFC531" Offset="0"/>
      <GradientStop Color="#FF5A3C" Offset=".55"/>
      <GradientStop Color="#F0246E" Offset="1"/>
    </LinearGradientBrush>
  </Canvas.Resources>

  <Rectangle Canvas.Left="30" Canvas.Top="86" Width="140" Height="140" RadiusX="42" RadiusY="42" Fill="{StaticResource Light}" Opacity="$haze">
    <Rectangle.Effect><BlurEffect Radius="44" RenderingBias="Quality"/></Rectangle.Effect>
  </Rectangle>
  <Rectangle Canvas.Left="30" Canvas.Top="86" Width="140" Height="140" RadiusX="42" RadiusY="42" Fill="{StaticResource Light}"/>

  <Canvas Width="256" Height="256">
    <Canvas.Clip><RectangleGeometry Rect="85,29,142,142" RadiusX="41" RadiusY="41"/></Canvas.Clip>
    <Rectangle Width="256" Height="256" Fill="#FF2A2430"/>
    <Rectangle Canvas.Left="26" Canvas.Top="82" Width="148" Height="148" RadiusX="46" RadiusY="46" Fill="{StaticResource Light}">
      <Rectangle.Effect><BlurEffect Radius="40" RenderingBias="Quality"/></Rectangle.Effect>
    </Rectangle>
    <Rectangle Width="256" Height="256">
      <Rectangle.Fill>
        <LinearGradientBrush StartPoint=".35,.1" EndPoint=".9,.7">
          <GradientStop Color="#66FFFFFF" Offset="0"/>
          <GradientStop Color="#1FFFFFFF" Offset="1"/>
        </LinearGradientBrush>
      </Rectangle.Fill>
    </Rectangle>
  </Canvas>
  <Rectangle Canvas.Left="82" Canvas.Top="26" Width="148" Height="148" RadiusX="44" RadiusY="44" StrokeThickness="$edge">
    <Rectangle.Stroke>
      <LinearGradientBrush StartPoint="0,0" EndPoint="1,1">
        <GradientStop Color="#FFFFFFFF" Offset="0"/>
        <GradientStop Color="#B3FFFFFF" Offset="1"/>
      </LinearGradientBrush>
    </Rectangle.Stroke>
  </Rectangle>
</Canvas>
"@
    [Windows.Markup.XamlReader]::Load((New-Object System.Xml.XmlNodeReader $x))
}

function New-LogoBitmap([int]$pixels) {
    $box = New-Object Windows.Controls.Viewbox
    $box.Child = New-LogoDrawing $pixels
    $size = New-Object Windows.Size $pixels, $pixels
    $box.Measure($size); $box.Arrange((New-Object Windows.Rect $size)); $box.UpdateLayout()
    $bitmap = New-Object Windows.Media.Imaging.RenderTargetBitmap $pixels, $pixels, 96, 96, ([Windows.Media.PixelFormats]::Pbgra32)
    $bitmap.Render($box)
    $bitmap
}

function New-LogoPng([int]$pixels) {
    $encoder = New-Object Windows.Media.Imaging.PngBitmapEncoder
    $encoder.Frames.Add([Windows.Media.Imaging.BitmapFrame]::Create((New-LogoBitmap $pixels)))
    $memory = New-Object IO.MemoryStream
    $encoder.Save($memory)
    , $memory.ToArray()
}

# Icon sizes below 256 are stored as plain pixels, bottom row first, which every program can read.
function New-LogoIconImage([int]$pixels) {
    $flat = New-Object Windows.Media.Imaging.FormatConvertedBitmap (New-LogoBitmap $pixels), ([Windows.Media.PixelFormats]::Bgra32), $null, 0
    $stride = $pixels * 4
    $data = New-Object byte[] ($stride * $pixels)
    $flat.CopyPixels($data, $stride, 0)
    $maskSize = [int]([math]::Ceiling($pixels / 32) * 4 * $pixels)
    $memory = New-Object IO.MemoryStream
    $writer = New-Object IO.BinaryWriter $memory
    $writer.Write([int]40); $writer.Write([int]$pixels); $writer.Write([int]($pixels * 2))
    $writer.Write([uint16]1); $writer.Write([uint16]32); $writer.Write([int]0)
    $writer.Write([int]($data.Length + $maskSize))
    foreach ($unused in 1..4) { $writer.Write([int]0) }
    for ($row = $pixels - 1; $row -ge 0; $row--) { $writer.Write($data, $row * $stride, $stride) }
    $writer.Write((New-Object byte[] $maskSize))
    , $memory.ToArray()
}

[IO.File]::WriteAllBytes("$PSScriptRoot\logo.png", (New-LogoPng 1024))

# An .ico file is a small list followed by one picture per size.
$sizes = 16, 20, 24, 32, 48, 64, 128, 256
$pictures = foreach ($s in $sizes) { if ($s -lt 256) { , (New-LogoIconImage $s) } else { , (New-LogoPng $s) } }
$out = New-Object IO.MemoryStream
$w = New-Object IO.BinaryWriter $out
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $side = [byte]($sizes[$i] % 256)
    $w.Write($side); $w.Write($side); $w.Write([uint16]0)
    $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$pictures[$i].Length); $w.Write([uint32]$offset)
    $offset += $pictures[$i].Length
}
foreach ($p in $pictures) { $w.Write([byte[]]$p) }
[IO.File]::WriteAllBytes("$PSScriptRoot\logo.ico", $out.ToArray())
"Saved logo.png and logo.ico"
