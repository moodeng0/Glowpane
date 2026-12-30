using System.Collections.Concurrent;
using System.IO;
using System.Net.Sockets;
using System.Text;
using System.Windows;
using System.Windows.Media;

namespace Glowpane;

/// <summary>
/// Talks to the lights. It sends messages to OpenRGB, which runs in the background
/// on this PC only (address 127.0.0.1, port 6742).
/// </summary>
public sealed class LightClient : IDisposable
{
    private const int GetDeviceCount = 0;
    private const int GetDevice = 1;
    private const int SetProtocol = 40;
    private const int SetAppName = 50;
    private const int DeviceListUpdated = 100;
    private const int ResizeZone = 1000;
    private const int SetColors = 1050;
    private const int UseCustomMode = 1100;
    private const int SetMode = 1101;
    private const uint ProtocolVersion = 3;

    private static readonly TimeSpan ReplyTimeout = TimeSpan.FromSeconds(5);

    private readonly ConcurrentDictionary<int, TaskCompletionSource<byte[]>> _waiting = new();
    private TcpClient? _connection;
    private NetworkStream? _stream;
    private volatile Exception? _closedBecause;

    /// <summary>Runs when something is plugged in or unplugged.</summary>
    public event Action? DeviceListChanged;

    public async Task ConnectAsync(CancellationToken cancel)
    {
        Dispose();
        _closedBecause = null;

        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        timeout.CancelAfter(ReplyTimeout);
        var connection = new TcpClient { NoDelay = true };
        _connection = connection;
        await connection.ConnectAsync("127.0.0.1", 6742, timeout.Token);
        _stream = connection.GetStream();
        _ = ListenAsync(_stream);

        await AskAsync(0, SetProtocol, BitConverter.GetBytes(ProtocolVersion));
        await SendAsync(0, SetAppName, Encoding.ASCII.GetBytes("Glowpane\0"));
    }

    /// <summary>Asks for every device that was found, whatever the brand.</summary>
    public async Task<List<LightDevice>> GetDevicesAsync()
    {
        int count = BitConverter.ToInt32(await AskAsync(0, GetDeviceCount, []));
        var devices = new List<LightDevice>();
        for (int i = 0; i < count; i++)
            devices.Add(ReadDevice(i, await AskAsync(i, GetDevice, BitConverter.GetBytes(ProtocolVersion))));
        return devices;
    }

    /// <summary>Switches a device to the mode where we choose the colors.</summary>
    public Task UseCustomColorsAsync(LightDevice device) => SendAsync(device.Index, UseCustomMode, []);

    /// <summary>Sends one color per light.</summary>
    public Task SetColorsAsync(LightDevice device, Rgb[] colors)
    {
        using var memory = new MemoryStream();
        using var writer = new BinaryWriter(memory);
        writer.Write(4 + 2 + colors.Length * 4);
        WriteColors(writer, colors);
        return SendAsync(device.Index, SetColors, memory.ToArray());
    }

    /// <summary>Starts one of the device's own built-in modes.</summary>
    public Task SetModeAsync(LightDevice device, LightMode mode)
    {
        using var memory = new MemoryStream();
        using var writer = new BinaryWriter(memory);
        writer.Write(0);                            // total size, filled in at the end
        writer.Write(mode.Index);
        var name = Encoding.UTF8.GetBytes(mode.Name + "\0");
        writer.Write((ushort)name.Length);
        writer.Write(name);
        writer.Write(mode.Value);
        foreach (uint value in new[] { mode.Flags, mode.SpeedMin, mode.SpeedMax, mode.BrightnessMin, mode.BrightnessMax,
                                       mode.ColorsMin, mode.ColorsMax, mode.Speed, mode.Brightness, mode.Direction, mode.ColorMode })
            writer.Write(value);
        WriteColors(writer, Array.ConvertAll(mode.Colors, c => (Rgb)c));
        writer.Seek(0, SeekOrigin.Begin);
        writer.Write((int)memory.Length);
        return SendAsync(device.Index, SetMode, memory.ToArray());
    }

    /// <summary>Tells a fan header how many lights are plugged into it. OpenRGB remembers this.</summary>
    public Task SetLightCountAsync(LightDevice device, LightZone zone, int count) =>
        SendAsync(device.Index, ResizeZone, [.. BitConverter.GetBytes(zone.Index), .. BitConverter.GetBytes(count)]);

    public void ThrowIfClosed()
    {
        if (_closedBecause is { } reason)
            throw new IOException("The connection to OpenRGB closed.", reason);
    }

    public void Dispose()
    {
        _connection?.Dispose();
        _connection = null;
        _stream = null;
    }

    // ---- Messages. Each starts with 16 bytes: "ORGB", device number, message type, size. ----

    private async Task SendAsync(int device, int type, byte[] data)
    {
        var stream = _stream ?? throw new IOException("Not connected.");
        var message = new byte[16 + data.Length];
        Encoding.ASCII.GetBytes("ORGB").CopyTo(message, 0);
        BitConverter.GetBytes(device).CopyTo(message, 4);
        BitConverter.GetBytes(type).CopyTo(message, 8);
        BitConverter.GetBytes(data.Length).CopyTo(message, 12);
        data.CopyTo(message, 16);
        await stream.WriteAsync(message);
    }

    private async Task<byte[]> AskAsync(int device, int type, byte[] data)
    {
        var reply = new TaskCompletionSource<byte[]>(TaskCreationOptions.RunContinuationsAsynchronously);
        _waiting[type] = reply;
        try
        {
            await SendAsync(device, type, data);
            return await reply.Task.WaitAsync(ReplyTimeout);
        }
        finally
        {
            _waiting.TryRemove(type, out _);
        }
    }

    // Reads everything OpenRGB sends, for as long as we're connected.
    private async Task ListenAsync(NetworkStream stream)
    {
        try
        {
            var header = new byte[16];
            while (true)
            {
                await stream.ReadExactlyAsync(header);
                int size = BitConverter.ToInt32(header, 12);
                if (Encoding.ASCII.GetString(header, 0, 4) != "ORGB" || size is < 0 or > 16_000_000)
                    throw new IOException("Got a message that isn't from OpenRGB.");
                var data = new byte[size];
                await stream.ReadExactlyAsync(data);

                int type = BitConverter.ToInt32(header, 8);
                if (type == DeviceListUpdated)
                    DeviceListChanged?.Invoke();
                else if (_waiting.TryGetValue(type, out var reply))
                    reply.TrySetResult(data);
            }
        }
        catch (Exception ex)
        {
            if (!ReferenceEquals(stream, _stream)) return;  // we closed it ourselves
            _closedBecause = ex;
            foreach (var reply in _waiting.Values)
                reply.TrySetException(new IOException("The connection to OpenRGB closed.", ex));
        }
    }

    private static void WriteColors(BinaryWriter writer, Rgb[] colors)
    {
        writer.Write((ushort)colors.Length);
        foreach (var c in colors)
        {
            writer.Write(c.R);
            writer.Write(c.G);
            writer.Write(c.B);
            writer.Write((byte)0);
        }
    }

    // ---- Reading a device. The fields must be read in the exact order OpenRGB sends them. ----

    private static LightDevice ReadDevice(int index, byte[] data)
    {
        using var reader = new BinaryReader(new MemoryStream(data));
        reader.ReadInt32();                         // total size
        int kind = reader.ReadInt32();
        string name = ReadText(reader);
        for (int i = 0; i < 5; i++) ReadText(reader); // brand, description, version, serial, location

        int modeCount = reader.ReadUInt16();
        int activeMode = reader.ReadInt32();
        var modes = new List<LightMode>();
        for (int i = 0; i < modeCount; i++) modes.Add(ReadMode(reader, i));

        int zoneCount = reader.ReadUInt16();
        var zones = new List<LightZone>();
        var positions = new List<Point>();
        for (int i = 0; i < zoneCount; i++) zones.Add(ReadZone(reader, i, positions));

        int lights = reader.ReadUInt16();
        for (int i = 0; i < lights; i++)
        {
            ReadText(reader);
            reader.ReadInt32();
        }
        var colors = ReadColors(reader);

        // The two counts should match. If they ever don't, trust the list of lights.
        while (positions.Count < lights) positions.Add(new Point(.5, .5));
        if (positions.Count > lights) positions.RemoveRange(lights, positions.Count - lights);

        return new LightDevice
        {
            Index = index,
            Name = name,
            Kind = Enum.IsDefined((DeviceKind)kind) ? (DeviceKind)kind : DeviceKind.Other,
            Modes = modes,
            Zones = zones,
            Positions = [.. positions],
            ActiveMode = activeMode,
            FirstColor = colors.Length > 0 ? colors[0] : Colors.Black,
        };
    }

    private static LightMode ReadMode(BinaryReader reader, int index) => new()
    {
        Index = index,
        Name = ReadText(reader),
        Value = reader.ReadInt32(),
        Flags = reader.ReadUInt32(),
        SpeedMin = reader.ReadUInt32(),
        SpeedMax = reader.ReadUInt32(),
        BrightnessMin = reader.ReadUInt32(),
        BrightnessMax = reader.ReadUInt32(),
        ColorsMin = reader.ReadUInt32(),
        ColorsMax = reader.ReadUInt32(),
        Speed = reader.ReadUInt32(),
        Brightness = reader.ReadUInt32(),
        Direction = reader.ReadUInt32(),
        ColorMode = reader.ReadUInt32(),
        Colors = ReadColors(reader),
    };

    private static LightZone ReadZone(BinaryReader reader, int index, List<Point> positions)
    {
        string name = ReadText(reader);
        reader.ReadInt32();                         // zone type
        int min = reader.ReadInt32(), max = reader.ReadInt32(), count = reader.ReadInt32();

        // Start with the lights in a straight line.
        var places = new Point[count];
        for (int i = 0; i < count; i++) places[i] = new Point((i + .5) / count, .5);

        // Keyboards also send a grid showing where each key is.
        if (reader.ReadUInt16() > 0)
        {
            int rows = reader.ReadInt32(), columns = reader.ReadInt32();
            for (int row = 0; row < rows; row++)
                for (int column = 0; column < columns; column++)
                {
                    uint light = reader.ReadUInt32();
                    if (light < count) places[light] = new Point((column + .5) / columns, (row + .5) / rows);
                }
        }
        positions.AddRange(places);
        return new LightZone(index, name, count, min, max);
    }

    private static Color[] ReadColors(BinaryReader reader)
    {
        var colors = new Color[reader.ReadUInt16()];
        for (int i = 0; i < colors.Length; i++)
        {
            colors[i] = Color.FromRgb(reader.ReadByte(), reader.ReadByte(), reader.ReadByte());
            reader.ReadByte();
        }
        return colors;
    }

    private static string ReadText(BinaryReader reader)
    {
        int length = reader.ReadUInt16();
        return Encoding.UTF8.GetString(reader.ReadBytes(length)).TrimEnd('\0');
    }
}
