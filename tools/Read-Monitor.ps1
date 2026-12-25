$ErrorActionPreference = 'Stop'

Add-Type @'
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;

public static class ReadOnlyMonitor {
    [StructLayout(LayoutKind.Sequential)]
    struct Point { public int X, Y; }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct Physical {
        public IntPtr Handle;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)]
        public string Name;
    }

    [DllImport("user32.dll")] static extern IntPtr MonitorFromPoint(Point p, uint flags);
    [DllImport("dxva2.dll", SetLastError = true)] static extern bool GetNumberOfPhysicalMonitorsFromHMONITOR(IntPtr monitor, out uint count);
    [DllImport("dxva2.dll", SetLastError = true)] static extern bool GetPhysicalMonitorsFromHMONITOR(IntPtr monitor, uint count, [Out] Physical[] items);
    [DllImport("dxva2.dll", SetLastError = true)] static extern bool DestroyPhysicalMonitor(IntPtr monitor);
    [DllImport("dxva2.dll", SetLastError = true)] static extern bool GetVCPFeatureAndVCPFeatureReply(IntPtr monitor, byte code, IntPtr type, out uint current, out uint maximum);

    public static void Probe() {
        var primary = MonitorFromPoint(new Point(), 1);
        uint count;
        if (!GetNumberOfPhysicalMonitorsFromHMONITOR(primary, out count)) throw new Win32Exception();
        Console.WriteLine("Primary physical monitor count: {0}", count);
        if (count != 1) throw new InvalidOperationException("Primary physical monitor is not unique");
        var monitor = new Physical[1];
        try {
            if (!GetPhysicalMonitorsFromHMONITOR(primary, count, monitor)) throw new Win32Exception();
            Console.WriteLine("Physical description: {0}", monitor[0].Name);
            for (int sample = 1; sample <= 3; ++sample) {
                uint current, maximum;
                var clock = Stopwatch.StartNew();
                if (!GetVCPFeatureAndVCPFeatureReply(monitor[0].Handle, 0x10, IntPtr.Zero, out current, out maximum)) throw new Win32Exception();
                clock.Stop();
                if (maximum == 0 || current > maximum) throw new InvalidOperationException("Invalid VCP range");
                Console.WriteLine("{0}: {1}/{2}, {3:F3} ms", sample, current, maximum, clock.Elapsed.TotalMilliseconds);
            }
        } finally {
            if (monitor[0].Handle != IntPtr.Zero) DestroyPhysicalMonitor(monitor[0].Handle);
        }
    }
}
'@

[ReadOnlyMonitor]::Probe()
