using System;
using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Threading;

public static class FirstWheelNative {
    [StructLayout(LayoutKind.Sequential)]
    struct MouseInput {
        public int X, Y;
        public uint Data, Flags, Time;
        public UIntPtr Extra;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct Input {
        public uint Type;
        public MouseInput Mouse;
    }

    public struct Trial {
        public long MoveStart, MoveEnd, WheelStart, WheelEnd;
        public int Direction;
    }

    [DllImport("user32.dll", SetLastError = true)]
    static extern uint SendInput(uint count, ref Input inputs, int size);
    [DllImport("user32.dll")]
    static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll", SetLastError = true)]
    static extern IntPtr SendMessageTimeoutW(IntPtr window, uint message, UIntPtr w, IntPtr l,
        uint flags, uint ms, out UIntPtr result);

    static readonly int InputSize = Marshal.SizeOf(typeof(Input));

    public static ulong Message(IntPtr window, uint message, int value) {
        UIntPtr result;
        if (SendMessageTimeoutW(window, message, new UIntPtr((uint)value), IntPtr.Zero, 2, 3000, out result) == IntPtr.Zero)
            throw new Win32Exception();
        return result.ToUInt64();
    }

    public static Trial Run(IntPtr window, int index, int x, int y, int delayMs) {
        DesktopNative.Move(100, 160);
        Thread.Sleep(35);
        ulong state = Message(window, 0x801f, index);
        if ((state & 0x100) != 0 || (state & 0xff) == 0)
            throw new InvalidOperationException("Trial must begin with a ready simulator and the hook unloaded.");
        int direction = (state & 0xff) <= 51 ? 120 : -120;
        int width = GetSystemMetrics(78), height = GetSystemMetrics(79);
        var move = new Input { Mouse = new MouseInput {
            X = (int)(((x - GetSystemMetrics(76)) * 65536L + width / 2) / width),
            Y = (int)(((y - GetSystemMetrics(77)) * 65536L + height / 2) / height),
            Flags = 0xe001
        }};
        var wheel = new Input { Mouse = new MouseInput { Flags = 0x0800, Data = unchecked((uint)direction) } };
        var trial = new Trial { MoveStart = Stopwatch.GetTimestamp(), Direction = direction };
        if (SendInput(1, ref move, InputSize) != 1) throw new Win32Exception();
        trial.MoveEnd = Stopwatch.GetTimestamp();
        long due = trial.MoveStart + (long)delayMs * Stopwatch.Frequency / 1000;
        do { trial.WheelStart = Stopwatch.GetTimestamp(); }
        while (trial.WheelStart < due);
        if (SendInput(1, ref wheel, InputSize) != 1) throw new Win32Exception();
        trial.WheelEnd = Stopwatch.GetTimestamp();
        Thread.Sleep(45);
        return trial;
    }
}
