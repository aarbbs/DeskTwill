[CmdletBinding()]
param([switch]$Check, [switch]$Smoke, [switch]$Previews, [string]$TestDesktop, [switch]$Foreground)

# Only set process-local paths. Restore the caller's environment on every exit.
$ErrorActionPreference = 'Stop'
$surfaceTest = 'capture::content::allowed_window_surface'
$suite = $Check -or $Smoke -or $Previews
if ($suite -or $Foreground) {
    if (-not ('DeskTwillTestDesktop' -as [type])) {
        Add-Type -Path (Join-Path $PSScriptRoot 'scripts\TestDesktop.cs')
    }
    if ($TestDesktop) {
        [DeskTwillTestDesktop]::Verify($TestDesktop)
        Write-Output "Running tests on $TestDesktop (non-input desktop)"
    } elseif ($suite) {
        # Each higher level includes the preceding checks.
        $mode = if ($Previews) { '-Previews' } elseif ($Smoke) { '-Smoke' } else { '-Check' }
        if ($Foreground) { $mode += ' -Foreground' }
        [DeskTwillTestDesktop]::Run((Get-Command powershell.exe).Source, $PSCommandPath, $mode)
        if (-not $Foreground) { return }
    }
}

$previous = @{}
function Invoke-DeskTwillBuildTool {
    param([string]$Program, [string[]]$Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program $Arguments failed with exit code $LASTEXITCODE" }
}

function Test-DeskTwillWindowSurface {
    # On some inactive desktops WGC reports 0x0 for every window. Check an
    # independent, owned window first so real capture test failures still fail.
    [DeskTwillTestDesktop]::Verify($TestDesktop)
    Add-Type -AssemblyName System.Windows.Forms,System.Runtime.WindowsRuntime
    $factory = [System.Runtime.InteropServices.WindowsRuntime.WindowsRuntimeMarshal]::GetActivationFactory(
        [Windows.Graphics.Capture.GraphicsCaptureItem,Windows.Graphics.Capture,ContentType=WindowsRuntime])
    $probe = New-Object System.Windows.Forms.Form
    try {
        $probe.FormBorderStyle = 'None'
        $probe.ClientSize = New-Object System.Drawing.Size(320,180)
        [DeskTwillTestDesktop]::VerifyWindow($TestDesktop, $probe.Handle, $PID)
        $probe.Show()
        foreach ($delay in 100,600) {
            [System.Windows.Forms.Application]::DoEvents()
            Start-Sleep -Milliseconds $delay
            try {
                $size = [DeskTwillTestDesktop]::ProbeItem($TestDesktop, $factory, $probe.Handle).Size
            } catch [System.UnauthorizedAccessException] {
                # A denied WGC probe is distinct from failure to verify isolation.
                [DeskTwillTestDesktop]::VerifyWindow($TestDesktop, $probe.Handle, $PID)
                Write-Warning 'Windows.Graphics.Capture denied the isolated desktop probe.'
                return $false
            }
            if ($size.Width -ne 0 -or $size.Height -ne 0) { return $true }
        }
        return $false
    } finally { $probe.Dispose() }
}

Push-Location -LiteralPath $PSScriptRoot
try {
    $cache = Join-Path $PSScriptRoot '.local'
    New-Item -ItemType Directory -Force -Path $cache | Out-Null
    $paths = @{
        RUSTUP_HOME = Join-Path $cache 'rustup'
        CARGO_HOME = Join-Path $cache 'cargo'
        CARGO_TARGET_DIR = Join-Path $PSScriptRoot 'target'
        TEMP = $cache
        TMP = $cache
    }
    foreach ($name in $paths.Keys) {
        $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
        [Environment]::SetEnvironmentVariable($name, $paths[$name], 'Process')
    }
    $channel = (Select-String -Path 'rust-toolchain.toml' -Pattern '^channel\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
    $toolchain = "$channel-x86_64-pc-windows-msvc"
    if (-not (Test-Path -LiteralPath "$env:RUSTUP_HOME\toolchains\$toolchain\bin\cargo.exe")) {
        Invoke-DeskTwillBuildTool rustup @('toolchain','install',$toolchain,'--profile','minimal','--component','rustfmt,clippy','--no-self-update')
    }
    Invoke-DeskTwillBuildTool rustc @('-Vv')
    if ($Foreground -and -not $TestDesktop) {
        # Only the original caller can run this exact test. No GUI automation,
        # monitor capture or global hotkey tests are dispatched to this desktop.
        [DeskTwillTestDesktop]::VerifyForeground()
        $argsForCard = @('test','--release','--locked','--bin','desktwill')
        if ($Previews) { $argsForCard += @('--features','visual-tests') }
        $argsForCard += @($surfaceTest,'--','--ignored','--exact','--nocapture','--test-threads=1')
        Write-Output "Foreground: $surfaceTest (owned 320 x 180 card, top left)"
        Invoke-DeskTwillBuildTool cargo $argsForCard | Tee-Object -Variable result
        if (-not ($result -match '^test result: ok\. 1 passed;')) {
            throw "Expected exactly one passing foreground test: $surfaceTest"
        }
        return
    }
    if ($suite) {
        Invoke-DeskTwillBuildTool cargo @('fmt','--all','--','--check')
        Invoke-DeskTwillBuildTool cargo @('clippy','--release','--locked','--all-targets','--','-D','warnings')
        Invoke-DeskTwillBuildTool cargo @('test','--release','--locked')
    }
    if ($Smoke -or $Previews) {
        $features = @()
        if ($Previews) {
            New-Item -ItemType Directory -Force -Path '.local\previews' | Out-Null
            $features = @('--features','visual-tests')
            Invoke-DeskTwillBuildTool cargo @('clippy','--release','--locked','--all-targets','--features','visual-tests','--','-D','warnings')
        }
        $testArgs = @('--','--ignored','--nocapture','--test-threads=1')
        if ($Foreground) {
            Write-Output "Deferring $surfaceTest to the foreground worker"
            $testArgs += @('--skip', $surfaceTest)
        } elseif (-not (Test-DeskTwillWindowSurface)) {
            Write-Warning "SKIPPED $surfaceTest - No accessible Windows.Graphics.Capture surface for the isolated desktop probe."
            $testArgs += @('--skip', $surfaceTest)
        }
        Invoke-DeskTwillBuildTool cargo (@('test','--release','--locked') + $features + $testArgs)
    }
    Invoke-DeskTwillBuildTool cargo @('build','--release','--locked')
    New-Item -ItemType Directory -Force -Path 'dist' | Out-Null
    Copy-Item -LiteralPath 'target\release\desktwill.exe' -Destination 'dist\DeskTwill.exe' -Force
    Get-FileHash -Algorithm SHA256 -LiteralPath 'dist\DeskTwill.exe'
}
finally {
    foreach ($name in $previous.Keys) {
        [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process')
    }
    Pop-Location
}
