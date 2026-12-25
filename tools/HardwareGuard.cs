using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;

public sealed class HardwareGuard : IDisposable {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct Physical {
        public IntPtr Handle;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string Name;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct Device {
        public int Size;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string Name;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string Description;
        public uint Flags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string Id;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] public string Key;
    }

    public sealed class Sample {
        public uint Raw { get; private set; }
        public uint Maximum { get; private set; }
        public double Milliseconds { get; private set; }
        public Sample(uint raw, uint maximum, double ms) { Raw = raw; Maximum = maximum; Milliseconds = ms; }
    }

    [DllImport("user32.dll")] static extern IntPtr MonitorFromPoint(DesktopNative.Point p, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool EnumDisplayDevices(string device, uint index, ref Device info, uint flags);
    [DllImport("dxva2.dll", SetLastError = true)] static extern bool GetNumberOfPhysicalMonitorsFromHMONITOR(IntPtr monitor, out uint count);
    [DllImport("dxva2.dll", SetLastError = true)] static extern bool GetPhysicalMonitorsFromHMONITOR(IntPtr monitor, uint count, [Out] Physical[] items);
    [DllImport("dxva2.dll", SetLastError = true)] static extern bool DestroyPhysicalMonitor(IntPtr monitor);
    [DllImport("dxva2.dll", SetLastError = true)] static extern bool GetVCPFeatureAndVCPFeatureReply(IntPtr monitor, byte code, IntPtr type, out uint current, out uint maximum);
    [DllImport("dxva2.dll", SetLastError = true)] static extern bool SetVCPFeature(IntPtr monitor, byte code, uint value);

    readonly IntPtr logical;
    readonly string topology;
    IntPtr physical;

    static Device NewDevice() { return new Device { Size = Marshal.SizeOf(typeof(Device)) }; }

    static string DisplayTopology() {
        var result = new List<string>();
        for (uint i = 0; ; ++i) {
            var adapter = NewDevice();
            if (!EnumDisplayDevices(null, i, ref adapter, 0)) break;
            if ((adapter.Flags & 1) == 0) continue;
            result.Add(adapter.Name + ":" + adapter.Flags);
            for (uint j = 0; ; ++j) {
                var output = NewDevice();
                if (!EnumDisplayDevices(adapter.Name, j, ref output, 1)) break;
                result.Add(output.Name + ":" + output.Id + ":" + output.Flags);
            }
        }
        if (result.Count < 2) throw new InvalidOperationException("Display topology could not be identified.");
        return String.Join("|", result);
    }

    public HardwareGuard() {
        logical = MonitorFromPoint(new DesktopNative.Point(), 1);
        topology = DisplayTopology();
        uint count;
        if (!GetNumberOfPhysicalMonitorsFromHMONITOR(logical, out count)) throw new Win32Exception();
        if (count != 1) throw new InvalidOperationException("Primary physical monitor is not unique.");
        var handles = new Physical[1];
        if (!GetPhysicalMonitorsFromHMONITOR(logical, 1, handles)) {
            var error = new Win32Exception();
            if (handles[0].Handle != IntPtr.Zero) DestroyPhysicalMonitor(handles[0].Handle);
            throw error;
        }
        physical = handles[0].Handle;
    }

    public Sample Read() {
        if (logical != MonitorFromPoint(new DesktopNative.Point(), 1) || topology != DisplayTopology())
            throw new InvalidOperationException("Display topology changed; stop automatic writes.");
        uint raw, maximum;
        var watch = Stopwatch.StartNew();
        if (!GetVCPFeatureAndVCPFeatureReply(physical, 0x10, IntPtr.Zero, out raw, out maximum)) throw new Win32Exception();
        watch.Stop();
        if (maximum == 0 || raw > maximum) throw new InvalidOperationException("Invalid VCP range.");
        return new Sample(raw, maximum, watch.Elapsed.TotalMilliseconds);
    }

    public double RestoreIfExpected(uint expected, Sample original) {
        var current = Read();
        if (current.Maximum != original.Maximum || current.Raw != expected)
            throw new InvalidOperationException("Brightness or range changed; original value was not written.");
        var watch = Stopwatch.StartNew();
        if (!SetVCPFeature(physical, 0x10, original.Raw)) throw new Win32Exception();
        watch.Stop();
        return watch.Elapsed.TotalMilliseconds;
    }

    public void Dispose() {
        if (physical != IntPtr.Zero) {
            DestroyPhysicalMonitor(physical);
            physical = IntPtr.Zero;
        }
    }
}
