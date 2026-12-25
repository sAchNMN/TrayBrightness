using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

public static class DesktopNative {
    public static bool IsSimulator(string executable) {
        return Encoding.UTF8.GetString(File.ReadAllBytes(executable)).Contains("TrayBrightness.Test.Receiver");
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct Rect {
        public int Left, Top, Right, Bottom;
        public int X { get { return Left + (Right - Left) / 2; } }
        public int Y { get { return Top + (Bottom - Top) / 2; } }
        public override string ToString() { return String.Format("{0},{1},{2},{3}", Left, Top, Right, Bottom); }
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct Point {
        public int X, Y;
        public Point(int x, int y) { X = x; Y = y; }
    }

    [StructLayout(LayoutKind.Sequential)]
    struct IconId {
        public uint Size;
        public IntPtr Window;
        public uint Id;
        public Guid Guid;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct DeviceInterface {
        public uint Size, Type, Reserved;
        public Guid Class;
        public ushort Name;
    }

    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "FindWindowW")] static extern IntPtr FindWindowNative(string cls, string title);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr window, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr window, StringBuilder text, int size);
    delegate bool WindowVisitor(IntPtr window, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(WindowVisitor visitor, IntPtr data);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out Point point);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] public static extern uint GetGuiResources(IntPtr process, uint flags);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern uint RegisterWindowMessage(string message);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool PostMessage(IntPtr window, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll", SetLastError = true)]
    static extern IntPtr SendMessageTimeoutW(IntPtr window, uint message, uint w, ref DeviceInterface l,
        uint flags, uint ms, out UIntPtr result);
    [DllImport("user32.dll")] static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra);
    [DllImport("user32.dll")] static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    [DllImport("shell32.dll")] static extern int Shell_NotifyIconGetRect(ref IconId id, out Rect rect);

    public static void MonitorDeviceChange(IntPtr window, uint change) {
        var device = new DeviceInterface {
            Size = (uint)Marshal.SizeOf(typeof(DeviceInterface)),
            Type = 5,
            Class = new Guid("e6f07b5f-ee97-4a90-b076-33f57bf4eaa7")
        };
        UIntPtr result;
        if (SendMessageTimeoutW(window, 0x219, change, ref device, 2, 3000, out result) == IntPtr.Zero)
            throw new System.ComponentModel.Win32Exception();
    }

    public static IntPtr FindWindow(string cls, string title) {
        return FindWindowNative(cls, String.IsNullOrEmpty(title) ? null : title);
    }

    public static IntPtr FindProcessWindow(string cls, int processId) {
        IntPtr result = IntPtr.Zero;
        var text = new StringBuilder(128);
        EnumWindows(delegate(IntPtr window, IntPtr data) {
            uint owner;
            GetWindowThreadProcessId(window, out owner);
            if (owner != processId) return true;
            GetClassName(window, text, text.Capacity);
            if (text.ToString() != cls) return true;
            result = window;
            return false;
        }, IntPtr.Zero);
        return result;
    }

    public static Rect IconRect(IntPtr window) {
        IconId id = new IconId { Size = (uint)Marshal.SizeOf(typeof(IconId)), Window = window, Id = 1 };
        Rect rect;
        int result = Shell_NotifyIconGetRect(ref id, out rect);
        if (result < 0) Marshal.ThrowExceptionForHR(result);
        return rect;
    }

    public static int IconResult(IntPtr window) {
        IconId id = new IconId { Size = (uint)Marshal.SizeOf(typeof(IconId)), Window = window, Id = 1 };
        Rect rect;
        return Shell_NotifyIconGetRect(ref id, out rect);
    }

    public static Rect Bounds(IntPtr window) {
        Rect rect;
        if (!GetWindowRect(window, out rect)) throw new InvalidOperationException("Cannot read window bounds");
        return rect;
    }

    public static string RootClass(int x, int y) {
        var text = new StringBuilder(128);
        GetClassName(GetAncestor(WindowFromPoint(new Point(x, y)), 2), text, text.Capacity);
        return text.ToString();
    }

    public static void Wheel(int delta, bool horizontal) {
        mouse_event(horizontal ? 0x1000U : 0x0800U, 0, 0, unchecked((uint)delta), UIntPtr.Zero);
    }

    public static void Move(int x, int y) {
        int left = GetSystemMetrics(76), top = GetSystemMetrics(77);
        int width = GetSystemMetrics(78), height = GetSystemMetrics(79);
        uint nx = (uint)(((x - left) * 65536L + width / 2) / width);
        uint ny = (uint)(((y - top) * 65536L + height / 2) / height);
        mouse_event(0xe001, nx, ny, 0, UIntPtr.Zero);
    }

    public static void Button(bool right, bool down) {
        mouse_event(right ? (down ? 8U : 16U) : (down ? 2U : 4U), 0, 0, 0, UIntPtr.Zero);
    }

    public static void Click(bool right) {
        Button(right, true);
        Button(right, false);
    }

    public static void Key(byte key) {
        keybd_event(key, 0, 0, UIntPtr.Zero);
        keybd_event(key, 0, 2, UIntPtr.Zero);
    }
}
