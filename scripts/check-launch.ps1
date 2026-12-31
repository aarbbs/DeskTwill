# By default verify the packaged launcher. MCP modes only use synthetic input
# and their own instrumented test process on a fresh, verified desktop.
param([string]$TestDesktop, [switch]$Mcp, [switch]$McpStdio, [switch]$Foreground, [switch]$Background, [switch]$SideBySide)

$ErrorActionPreference = 'Stop'
if (-not ('DeskTwillTestDesktop' -as [type])) {
    Add-Type -Path (Join-Path $PSScriptRoot 'TestDesktop.cs')
}
if ($Foreground -and $Background) { throw 'Choose one launcher position' }
if (-not ($Mcp -or $McpStdio -or $TestDesktop -or $Background)) { $Foreground = $true }
if ($Foreground) {
    if ($TestDesktop -or $Mcp -or $McpStdio) {
        throw 'Foreground mode is for the launcher only. MCP requires its dedicated desktop.'
    }
    [DeskTwillTestDesktop]::VerifyForeground()
} elseif (-not $TestDesktop) {
    $mode = if ($Mcp) { '-Mcp' } elseif ($McpStdio) { '-McpStdio' } elseif ($SideBySide) { '-SideBySide' } else { '' }
    [DeskTwillTestDesktop]::Run((Get-Command powershell.exe).Source, $PSCommandPath, $mode)
    return
} else {
    [DeskTwillTestDesktop]::Verify($TestDesktop)
}
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
if ($Mcp) {
    $releaseFiles = @('Cargo.toml', 'Cargo.lock', 'build.rs', 'build.ps1', 'dist\DeskTwill.exe') |
        Where-Object { Test-Path -LiteralPath $_ }
    $before = (Get-FileHash -LiteralPath $releaseFiles).Hash
    & .\mcp\smoke.ps1 -TestDesktop $TestDesktop
    if (Compare-Object $before (Get-FileHash -LiteralPath $releaseFiles).Hash) {
        throw 'Release files changed during the MCP smoke test'
    }
    "Release inputs and existing packaged binary unchanged"
    return
}
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class DeskTwillLaunch {
  [StructLayout(LayoutKind.Sequential)]
  struct Rect { public int left, top, right, bottom; }
  [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr h, out Rect rect);
  [DllImport("user32.dll")] private static extern bool SystemParametersInfoW(uint action, uint param, out Rect rect, uint flags);
  [DllImport("user32.dll")] public static extern bool IsHungAppWindow(IntPtr h);
  public static string Corner(IntPtr h) {
    Rect window, work;
    if (!GetWindowRect(h, out window) || !SystemParametersInfoW(48, 0, out work, 0) ||
        window.left < work.left || window.left > work.left + 10 ||
        window.top < work.top || window.top > work.top + 10 ||
        window.right > work.left + (work.right - work.left) * 2 / 5 + 1 ||
        window.bottom > work.top + (work.bottom - work.top) * 2 / 5 + 1)
      throw new InvalidOperationException("Test launcher is outside the top-left corner.");
    return String.Format("({0},{1}) {2} x {3}", window.left, window.top,
        window.right - window.left, window.bottom - window.top);
  }
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,uint msg,IntPtr w,IntPtr l);
  [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] private static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int height, uint flags);
  public static void MoveForRestore(IntPtr h) {
    Rect r, work;
    if (!GetWindowRect(h, out r) || !SystemParametersInfoW(48, 0, out work, 0) ||
        !SetWindowPos(h, IntPtr.Zero, work.left + 24, work.top + 22,
          r.right - r.left - 64, r.bottom - r.top - 48, 0x14))
      throw new InvalidOperationException("Could not reposition the test launcher");
  }
  public static int[] Frame(IntPtr h) {
    Rect r;
    if (!GetWindowRect(h, out r)) throw new InvalidOperationException("Cannot read window bounds");
    return new[] { r.left, r.top, r.right, r.bottom };
  }
  [DllImport("user32.dll")] public static extern uint GetClipboardSequenceNumber();
  [DllImport("user32.dll")] private static extern bool EnumWindows(E cb,IntPtr data);
  [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowText(IntPtr h,System.Text.StringBuilder buf,int max);
  private delegate bool E(IntPtr h,IntPtr p);
  public static IntPtr Window(uint target) {
    IntPtr found=IntPtr.Zero;
    EnumWindows((h,data)=> {
        uint pid;
        GetWindowThreadProcessId(h,out pid);
        if (pid!=target) return true;
        var b=new System.Text.StringBuilder(30);
        GetWindowText(h,b,30);
        if (b.ToString()!="DeskTwill") return true;
        found=h;
        return false;
    },IntPtr.Zero);
    return found;
  }
}
'@
if ($McpStdio) {
    & .\mcp\serve.ps1 -TestDesktop $TestDesktop
    return
}
$package = if ($SideBySide) { 'dist\side-by-side\DeskTwill.exe' } else { 'dist\DeskTwill.exe' }
$exe=(Resolve-Path -LiteralPath $package).Path
$info=Get-Item -LiteralPath $exe
$info.VersionInfo.FileVersion
$info.Length
$hash=(Get-FileHash -LiteralPath $exe).Hash
if ($info.VersionInfo.FileVersion -ne '0.9.0'){throw 'unexpected version'}
if ($info.VersionInfo.ProductName -cne 'DeskTwill' -or $info.VersionInfo.FileDescription -cne 'DeskTwill') {
    throw 'unexpected product name or file description'
}
if ($hash -ne (Get-FileHash -LiteralPath 'target\release\desktwill.exe').Hash){throw "release hash differs"}
$hash
$clip=[DeskTwillLaunch]::GetClipboardSequenceNumber()
# A Win32 desktop does not isolate the user profile or Windows clipboard.
# Always start with a fresh, opt-out database, even if the user enabled history.
$profileDir = Join-Path $PWD ('.local\launch-' + [Guid]::NewGuid().ToString('N'))
# Reopen the same isolated profile after normal, maximized and minimized exits.
# The top-left foreground check remains a single, non-interactive launch.
$rounds = if ($Foreground) { 1 } else { 4 }
for ($round = 1; $round -le $rounds; $round++) {
    $originalLocal = $env:LOCALAPPDATA
    try {
        $env:LOCALAPPDATA = $profileDir
        if ($Foreground) {
            $p=[DeskTwillTestDesktop]::StartForegroundLauncher($exe)
        } else {
            $p=[DeskTwillTestDesktop]::StartLauncher($TestDesktop, $exe)
        }
    } finally {
        $env:LOCALAPPDATA = $originalLocal
    }
    $h=[IntPtr]::Zero
    try {
        for($i=0;$i -lt 70 -and -not $p.HasExited;$i++){
            $h=[DeskTwillLaunch]::Window($p.Id)
            if ($h -ne [IntPtr]::Zero -and (-not $Foreground -or [DeskTwillLaunch]::IsWindowVisible($h))) { break }
            Start-Sleep -Milliseconds 100
        }
        if($h -eq [IntPtr]::Zero){throw "no launcher"}
        if ($Foreground) {
            [DeskTwillTestDesktop]::VerifyForegroundWindow($h, $p.Id)
            "Test launcher at $([DeskTwillLaunch]::Corner($h)) without activation"
        } else {
            [DeskTwillTestDesktop]::VerifyWindow($TestDesktop, $h, $p.Id)
        }
        Start-Sleep -Milliseconds 600
        $p.Refresh()
        if(-not [DeskTwillLaunch]::IsWindowVisible($h) -or [DeskTwillLaunch]::IsHungAppWindow($h) -or -not $p.Responding){throw "window unresponsive"}
        if ($Foreground) {
            [DeskTwillTestDesktop]::VerifyForegroundWindow($h, $p.Id)
            "DeskTwill visible and responding at $([DeskTwillLaunch]::Corner($h))"
        } else {
            [DeskTwillTestDesktop]::VerifyWindow($TestDesktop, $h, $p.Id)
            "Launcher text $($p.MainWindowTitle), visible and responding on $TestDesktop (non-input desktop)"
            if ($round -eq 1) {
                [DeskTwillLaunch]::MoveForRestore($h)
                Start-Sleep -Milliseconds 350
                $normal = [DeskTwillLaunch]::Frame($h)
                "Moved and resized test launcher to $normal"
            } else {
                if ([DeskTwillLaunch]::IsIconic($h)) { throw 'Launched minimized' }
                if ([DeskTwillLaunch]::IsZoomed($h) -ne ($round -eq 3)) { throw 'Unexpected startup maximize state' }
                if ($round -eq 3) {
                    [void][DeskTwillLaunch]::ShowWindowAsync($h,9)
                    Start-Sleep -Milliseconds 400
                }
                $actual = [DeskTwillLaunch]::Frame($h)
                foreach ($i in 0..3) {
                    if ([Math]::Abs($actual[$i] - $normal[$i]) -gt 1) { throw "Expected $normal, restored $actual" }
                }
                "Launch $round restored normal bounds $actual"
                if ($round -eq 2) {
                    [void][DeskTwillLaunch]::ShowWindowAsync($h,3)
                    Start-Sleep -Milliseconds 400
                    if (-not [DeskTwillLaunch]::IsZoomed($h)) { throw 'Maximize failed' }
                } elseif ($round -eq 3) {
                    [void][DeskTwillLaunch]::ShowWindowAsync($h,6)
                    Start-Sleep -Milliseconds 400
                    if (-not [DeskTwillLaunch]::IsIconic($h)) { throw 'Minimize failed' }
                }
            }
        }
    } finally {
        try {
            if ($h -ne [IntPtr]::Zero -and -not $p.HasExited) {
                if ($Foreground) {
                    [DeskTwillTestDesktop]::VerifyForegroundWindow($h, $p.Id)
                } else {
                    [DeskTwillTestDesktop]::VerifyWindow($TestDesktop, $h, $p.Id)
                }
                [void][DeskTwillLaunch]::PostMessage($h,16,[IntPtr]::Zero,[IntPtr]::Zero)
                if (-not $Foreground -and -not $p.WaitForExit(240)) {
                    # Choose Exit only on the isolated desktop.
                    [DeskTwillTestDesktop]::VerifyWindow($TestDesktop, $h, $p.Id)
                    [void][DeskTwillLaunch]::PostMessage($h,256,[IntPtr]88,[IntPtr]1)
                    [void][DeskTwillLaunch]::PostMessage($h,257,[IntPtr]88,[IntPtr]1)
                }
            }
            if (-not $p.WaitForExit(5000)){ throw 'launcher did not close' }
        } finally {
            if (-not $p.HasExited) { $p.Kill(); $p.WaitForExit() }
        }
    }
    if ($p.ExitCode -ne 0 -or $clip -ne [DeskTwillLaunch]::GetClipboardSequenceNumber()){throw "exit or clipboard"}
    "WM_CLOSE exit $($p.ExitCode), clipboard sequence unchanged"
}
$db = Join-Path $profileDir 'DeskTwill\desktwill.sqlite3'
if (-not (Test-Path -LiteralPath $db -PathType Leaf)) { throw 'Missing isolated database' }
Remove-Item -LiteralPath $db
[IO.Directory]::Delete((Join-Path $profileDir 'DeskTwill'))
[IO.Directory]::Delete($profileDir)
} finally {
    Pop-Location
}
