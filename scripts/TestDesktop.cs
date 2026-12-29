using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

// The full suite always uses a dedicated desktop. Only the two explicit
// foreground checks may use the active desktop. Never switch desktops.
public static class DeskTwillTestDesktop
{
    const string Prefix = "DeskTwill-Test-";
    const uint ReadObjects = 1, CreateWindow = 2, Name = 2;
    const uint UseShowWindow = 1, ForceOffFeedback = 0x80, UseStdHandles = 0x100;

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct StartupInfo {
        public int size;
        public string reserved, desktop, title;
        public uint x, y, width, height, columns, rows, fill, flags;
        public ushort show, padding;
        public IntPtr reserved2, stdin, stdout, stderr;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct ProcessInfo {
        public IntPtr process, thread;
        public int pid, tid;
    }

    [DllImport("user32", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr CreateDesktop(string name, IntPtr device, IntPtr mode, uint flags, uint access, IntPtr security);
    [DllImport("user32", SetLastError = true)]
    static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
    [DllImport("user32")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32", SetLastError = true)] static extern IntPtr GetThreadDesktop(uint tid);
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint pid);
    [DllImport("user32")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool GetUserObjectInformation(IntPtr obj, uint index, StringBuilder data, int bytes, out int needed);
    [DllImport("kernel32")] static extern uint GetCurrentThreadId();
    [DllImport("kernel32")] static extern IntPtr GetStdHandle(int id);
    [DllImport("kernel32")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateProcess(string exe, StringBuilder command, IntPtr pa, IntPtr ta,
        bool inherit, uint flags, IntPtr env, string dir, ref StartupInfo startup, out ProcessInfo info);

    static string DesktopName(IntPtr desktop)
    {
        var buffer = new StringBuilder(256);
        int needed;
        if (desktop == IntPtr.Zero || !GetUserObjectInformation(desktop, Name, buffer, buffer.Capacity * 2, out needed))
            throw new Win32Exception();
        return buffer.ToString();
    }

    public static void Verify(string expected)
    {
        if (!expected.StartsWith(Prefix, StringComparison.Ordinal) ||
            DesktopName(GetThreadDesktop(GetCurrentThreadId())) != expected)
            throw new InvalidOperationException("Refusing to test outside the dedicated desktop.");
        var input = OpenInputDesktop(0, false, ReadObjects);
        if (input == IntPtr.Zero) throw new Win32Exception();
        try {
            if (DesktopName(input) == expected)
                throw new InvalidOperationException("Refusing to test on the input desktop.");
        } finally { CloseDesktop(input); }
    }

    public static void VerifyWindow(string expected, IntPtr window, uint pid)
    {
        Verify(expected);
        VerifyOwner(expected, window, pid);
    }

    static void VerifyOwner(string expected, IntPtr window, uint pid)
    {
        uint owner;
        uint tid = GetWindowThreadProcessId(window, out owner);
        if (tid == 0 || owner != pid || DesktopName(GetThreadDesktop(tid)) != expected)
            throw new InvalidOperationException("Unexpected window owner or desktop.");
    }

    // Keep this separate from Verify: an input desktop must never pass the
    // isolated worker check, including when a caller supplies -TestDesktop.
    public static void VerifyForeground()
    {
        var input = OpenInputDesktop(0, false, ReadObjects);
        if (input == IntPtr.Zero) throw new Win32Exception();
        try {
            if (DesktopName(GetThreadDesktop(GetCurrentThreadId())) != "Default" ||
                DesktopName(input) != "Default")
                throw new InvalidOperationException("Foreground checks require the active Default desktop.");
        } finally { CloseDesktop(input); }
    }

    public static void VerifyForegroundWindow(IntPtr window, uint pid)
    {
        VerifyForeground();
        VerifyOwner("Default", window, pid);
        if (GetForegroundWindow() == window)
            throw new InvalidOperationException("Test launcher unexpectedly acquired focus.");
    }

    [ComImport, Guid("3628e81b-3cac-4c60-b7f4-23ce0e0c3356"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IGraphicsCaptureItemInterop {
        [return: MarshalAs(UnmanagedType.IUnknown)]
        object CreateForWindow(IntPtr window, ref Guid iid);
    }

    // Query only the worker's own probe window. No capture session is started.
    public static object ProbeItem(string desktop, object factory, IntPtr window)
    {
        VerifyWindow(desktop, window, (uint)Process.GetCurrentProcess().Id);
        Guid iid = new Guid("79c3f95b-31f7-4ec2-a464-632ef5d30760");
        return ((IGraphicsCaptureItemInterop)factory).CreateForWindow(window, ref iid);
    }

    static Process Start(string desktop, string exe, string args, string dir, bool console,
        IntPtr? input = null, bool startHidden = true)
    {
        var si = new StartupInfo {
            size = Marshal.SizeOf(typeof(StartupInfo)), desktop = @"WinSta0\" + desktop,
            flags = (startHidden ? UseShowWindow : 0u) | ForceOffFeedback
        };
        if (console) {
            si.flags |= UseStdHandles;
            si.stdin = input ?? GetStdHandle(-10);
            si.stdout = GetStdHandle(-11);
            si.stderr = GetStdHandle(-12);
        }
        var cmd = new StringBuilder("\"" + exe + "\" " + args);
        ProcessInfo pi;
        if (!CreateProcess(exe, cmd, IntPtr.Zero, IntPtr.Zero, console, 0, IntPtr.Zero, dir, ref si, out pi))
            throw new Win32Exception();
        try {
            var process = Process.GetProcessById(pi.pid);
            // Keep a handle open so ExitCode remains available after WM_CLOSE.
            GC.KeepAlive(process.Handle);
            return process;
        } finally {
            CloseHandle(pi.thread);
            CloseHandle(pi.process);
        }
    }

    public static Process StartLauncher(string desktop, string exe)
    {
        Verify(desktop);
        // Let the application restore its own normal/maximized state on the
        // verified non-input desktop. All foreground probes still start hidden.
        return Start(desktop, exe, "", Path.GetDirectoryName(exe), false, startHidden: false);
    }

    public static Process StartForegroundLauncher(string exe)
    {
        VerifyForeground();
        return Start("Default", exe, "--test-launch", Path.GetDirectoryName(exe), false);
    }

    public static Process StartMcpServer(string desktop, string exe, string endpoints,
        string artifacts, System.IO.Pipes.AnonymousPipeServerStream requests)
    {
        Verify(desktop);
        string args = "--app-id desktwill --endpoint-dir \"" + endpoints +
            "\" --artifact-dir \"" + artifacts + "\"";
        return Start(desktop, exe, args, Path.GetDirectoryName(exe), true,
            requests.ClientSafePipeHandle.DangerousGetHandle());
    }

    public static void Run(string shell, string script, string switches)
    {
        string name = Prefix + Guid.NewGuid().ToString("N");
        var desktop = CreateDesktop(name, IntPtr.Zero, IntPtr.Zero, 0, ReadObjects | CreateWindow, IntPtr.Zero);
        if (desktop == IntPtr.Zero) throw new Win32Exception();
        try {
            string args = "-NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"" +
                script + "\" -TestDesktop " + name + " " + switches;
            using (var worker = Start(name, shell, args, Path.GetDirectoryName(script), true)) {
                worker.WaitForExit();
                if (worker.ExitCode != 0)
                    throw new InvalidOperationException("Isolated test worker exited with code " + worker.ExitCode);
            }
        } finally { CloseDesktop(desktop); }
    }
}
