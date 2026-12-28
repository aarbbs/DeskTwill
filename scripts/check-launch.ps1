# By default verify the packaged launcher. MCP modes only use synthetic input
# and their own instrumented test process on a fresh, verified desktop.
param([string]$TestDesktop, [switch]$Mcp, [switch]$McpStdio)

$ErrorActionPreference = 'Stop'
if (-not ('DeskTwillTestDesktop' -as [type])) {
    Add-Type -Path (Join-Path $PSScriptRoot 'TestDesktop.cs')
}
if (-not $TestDesktop) {
    $mode = if ($Mcp) { '-Mcp' } elseif ($McpStdio) { '-McpStdio' } else { '' }
    [DeskTwillTestDesktop]::Run((Get-Command powershell.exe).Source, $PSCommandPath, $mode)
    return
}
[DeskTwillTestDesktop]::Verify($TestDesktop)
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
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,uint msg,IntPtr w,IntPtr l);
  [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr h, int cmd);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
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
$exe=(Resolve-Path 'dist\DeskTwill.exe').Path
$info=Get-Item -LiteralPath $exe
$info.VersionInfo.FileVersion
$info.Length
$hash=(Get-FileHash -LiteralPath $exe).Hash
if ($info.VersionInfo.FileVersion -ne '0.7.0'){throw 'unexpected version'}
if ($info.VersionInfo.ProductName -cne 'DeskTwill' -or $info.VersionInfo.FileDescription -cne 'DeskTwill') {
    throw 'unexpected product name or file description'
}
if ($hash -ne (Get-FileHash -LiteralPath 'target\release\desktwill.exe').Hash){throw "release hash differs"}
$hash
$clip=[DeskTwillLaunch]::GetClipboardSequenceNumber()
# A Win32 desktop does not isolate the user profile or Windows clipboard.
# Always start with a fresh, opt-out database, even if the user enabled history.
$profileDir = Join-Path $PWD ('.local\launch-' + [Guid]::NewGuid().ToString('N'))
$originalLocal = $env:LOCALAPPDATA
try {
    $env:LOCALAPPDATA = $profileDir
    $p=[DeskTwillTestDesktop]::StartLauncher($TestDesktop, $exe)
} finally {
    $env:LOCALAPPDATA = $originalLocal
}
$h=[IntPtr]::Zero
try {
    for($i=0;$i -lt 70 -and -not $p.HasExited;$i++){
        $h=[DeskTwillLaunch]::Window($p.Id)
        if($h -ne [IntPtr]::Zero){break}
        Start-Sleep -Milliseconds 100
    }
    if($h -eq [IntPtr]::Zero){throw "no launcher"}
    [DeskTwillTestDesktop]::VerifyWindow($TestDesktop, $h, $p.Id)
    [void][DeskTwillLaunch]::ShowWindowAsync($h,4)
    Start-Sleep -Milliseconds 600
    $p.Refresh()
    [DeskTwillTestDesktop]::VerifyWindow($TestDesktop, $h, $p.Id)
    if(-not [DeskTwillLaunch]::IsWindowVisible($h) -or -not $p.Responding){throw "window unresponsive"}
    "Launcher text $($p.MainWindowTitle), visible and responding on $TestDesktop (non-input desktop)"
} finally {
    if ($h -ne [IntPtr]::Zero) {
        [DeskTwillTestDesktop]::VerifyWindow($TestDesktop, $h, $p.Id)
        [void][DeskTwillLaunch]::PostMessage($h,16,[IntPtr]::Zero,[IntPtr]::Zero)
        Start-Sleep -Milliseconds 240
        if (-not $p.HasExited) {
            # Choose Exit in the first-close prompt, addressed only to our own HWND.
            [DeskTwillTestDesktop]::VerifyWindow($TestDesktop, $h, $p.Id)
            [void][DeskTwillLaunch]::PostMessage($h,256,[IntPtr]88,[IntPtr]1)
            [void][DeskTwillLaunch]::PostMessage($h,257,[IntPtr]88,[IntPtr]1)
        }
    }
    if (-not $p.WaitForExit(5000)){ $p.Kill(); throw 'launcher did not close' }
}
if ($p.ExitCode -ne 0 -or $clip -ne [DeskTwillLaunch]::GetClipboardSequenceNumber()){throw "exit or clipboard"}
"WM_CLOSE exit $($p.ExitCode), clipboard sequence unchanged"
$db = Join-Path $profileDir 'DeskTwill\desktwill.sqlite3'
if (-not (Test-Path -LiteralPath $db -PathType Leaf)) { throw 'Missing isolated database' }
Remove-Item -LiteralPath $db
[IO.Directory]::Delete((Join-Path $profileDir 'DeskTwill'))
[IO.Directory]::Delete($profileDir)
} finally {
    Pop-Location
}
