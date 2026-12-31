[CmdletBinding()]
param([switch]$ViewerBenchmark, [switch]$Benchmark, [switch]$SeedPreview, [switch]$Check, [switch]$Smoke, [switch]$Previews, [switch]$VideoPreview, [string]$TestDesktop, [switch]$Foreground, [switch]$SideBySide)

# Only set process-local paths. Restore the caller's environment on every exit.
$ErrorActionPreference = 'Stop'
$surfaceTest = 'capture::content::allowed_window_surface'
$suite = $Check -or $Smoke -or $Previews
$extended = $Smoke -or $Previews -or $VideoPreview -or $ViewerBenchmark
$viewerTest = 'ui::smoke::viewer_benchmark::large_files'
if ($ViewerBenchmark -and ($suite -or $Foreground -or $Benchmark -or $SeedPreview -or $VideoPreview)) { throw 'Run -ViewerBenchmark separately' }
$videoTest = 'ui::smoke::recording_preview'
if ($VideoPreview -and ($suite -or $Foreground -or $Benchmark -or $SeedPreview)) { throw 'Run -VideoPreview separately' }
if ($extended -or $Foreground -or $TestDesktop) {
    if (-not ('DeskTwillTestDesktop' -as [type])) {
        Add-Type -Path (Join-Path $PSScriptRoot 'scripts\TestDesktop.cs')
    }
    if ($TestDesktop) {
        if (-not $extended) { throw 'Only extended tests need a desktop worker' }
        [DeskTwillTestDesktop]::Verify($TestDesktop)
    }
}

$previous = @{}
function Invoke-DeskTwillBuildTool {
    param([string]$Program, [string[]]$Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program $Arguments failed with exit code $LASTEXITCODE" }
}

$testMutex = $null
$ownsTestMutex = $false
Push-Location -LiteralPath $PSScriptRoot
try {
    # Desktop workers share hotkeys, preview filenames and a Windows test
    # executable that cannot be relinked while running. Lock only in the parent.
    if (($extended -or $Foreground) -and -not $TestDesktop) {
        $testMutex = [Threading.Mutex]::new($false, 'Local\DeskTwill.WindowTests')
        try {
            $ownsTestMutex = $testMutex.WaitOne(0)
            if (-not $ownsTestMutex) {
                Write-Output 'Waiting for the previous DeskTwill window checks to finish'
                $ownsTestMutex = $testMutex.WaitOne()
            }
        } catch [Threading.AbandonedMutexException] {
            $ownsTestMutex = $true
        }
    }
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
    $previous['PATH'] = $env:PATH
    & "$PSScriptRoot\scripts\toolchain.ps1"
    if ($Benchmark -or $SeedPreview) {
        if ($suite -or $Foreground -or $TestDesktop -or ($Benchmark -and $SeedPreview)) { throw 'Run the performance and preview jobs separately' }
        $case = if ($Benchmark) { 'performance_baseline' } else { 'seed_preview' }
        Invoke-DeskTwillBuildTool cargo @('test','--release','--locked','--bin','desktwill',"store::lab::$case",'--','--ignored','--exact','--nocapture','--test-threads=1') | Tee-Object -Variable result
        if (-not ($result -match '^test result: ok\. 1 passed;')) { throw "Expected one completed $case" }
        if ($Benchmark) {
            Invoke-DeskTwillBuildTool cargo @('test','--release','--locked','--bin','desktwill','viewer::tests::benchmark_viewer','--','--ignored','--exact','--nocapture','--test-threads=1') | Tee-Object -Variable viewerResult
            if (-not ($viewerResult -match '^test result: ok\. 1 passed;')) { throw 'Expected one completed viewer benchmark' }
            # Give each resolution a process-cold first call.
            foreach ($size in '1080p','4k') {
                Invoke-DeskTwillBuildTool cargo @('test','--release','--locked','--bin','desktwill',"capture::detect::samples::benchmark_$size",'--','--ignored','--exact','--nocapture','--test-threads=1') | Tee-Object -Variable cropResult
                if (-not ($cropResult -match '^test result: ok\. 1 passed;')) { throw "Expected one $size smart crop benchmark" }
            }
        }
        return
    }
    if ($ViewerBenchmark) {
        if ($TestDesktop) {
            New-Item -ItemType Directory -Force -Path '.local\previews' | Out-Null
            $files = @(Get-ChildItem -LiteralPath '.local\tile-lab' -File | Where-Object { $_.Extension -in '.jpg','.png','.bmp','.tif','.tiff','.jpeg' } | Sort-Object Name)
            if (!$files.Count) { throw 'Place benchmark photos in .local\tile-lab first' }
            foreach ($file in $files) {
                $env:DESKTWILL_VIEWER_SAMPLE = $file.FullName
                Invoke-DeskTwillBuildTool cargo @('test','--release','--locked','--bin','desktwill','--features','visual-tests',$viewerTest,'--','--ignored','--exact','--nocapture','--test-threads=1') | Tee-Object -Variable result
                if (-not ($result -match '^test result: ok\. 1 passed;')) { throw "Viewer benchmark failed: $file" }
            }
        } else {
            [DeskTwillTestDesktop]::Run((Get-Command powershell.exe).Source, $PSCommandPath, '-ViewerBenchmark')
        }
        return
    }
    if ($VideoPreview) {
        if ($TestDesktop) {
            Invoke-DeskTwillBuildTool cargo @('test','--release','--locked','--bin','desktwill','--features','visual-tests',$videoTest,'--','--ignored','--exact','--nocapture','--test-threads=1') | Tee-Object -Variable result
            if (-not ($result -match '^test result: ok\. 1 passed;')) { throw 'Expected one recording preview' }
        } else {
            New-Item -ItemType Directory -Force -Path '.local\previews' | Out-Null
            [DeskTwillTestDesktop]::Run((Get-Command powershell.exe).Source, $PSCommandPath, '-VideoPreview')
        }
        return
    }
    # Only jobs that can show unbounded windows or grab input need this worker.
    if ($TestDesktop) {
        $features = @()
        if ($Previews) { $features = @('--features','visual-tests') }
        Write-Output "Running extended tests on $TestDesktop (non-input desktop)"
        Invoke-DeskTwillBuildTool cargo (@('test','--release','--locked') + $features +
            @('--','--ignored','--nocapture','--test-threads=1','--skip',$videoTest,'--skip',$viewerTest,'--skip',$surfaceTest,'--skip','viewer::tests::benchmark_viewer','--skip','store::lab::','--skip','capture::detect::samples::benchmark')) | Tee-Object -FilePath (Join-Path $cache 'extended-tests.log')
        return
    }
    Invoke-DeskTwillBuildTool rustc @('-Vv')
    if ($suite) {
        Write-Output 'Running regular checks in place without visible windows'
        Invoke-DeskTwillBuildTool cargo @('fmt','--all','--','--check')
        Invoke-DeskTwillBuildTool cargo @('clippy','--release','--locked','--all-targets','--','-D','warnings')
        Invoke-DeskTwillBuildTool cargo @('test','--release','--locked')
    }
    if ($extended) {
        $mode = '-Smoke'
        if ($Previews) {
            $mode = '-Previews'
            New-Item -ItemType Directory -Force -Path '.local\previews' | Out-Null
            Invoke-DeskTwillBuildTool cargo @('clippy','--release','--locked','--all-targets','--features','visual-tests','--','-D','warnings')
        }
        [DeskTwillTestDesktop]::Run((Get-Command powershell.exe).Source, $PSCommandPath, $mode)
        Get-Content -LiteralPath (Join-Path $cache 'extended-tests.log') | Select-String -CaseSensitive 'test result:|SKIPPED' | ForEach-Object { $_.Line }
    }
    if ($Foreground -or $extended) {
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
        if (-not $suite) { return }
    }
    Invoke-DeskTwillBuildTool cargo @('build','--release','--locked')
    $packageDir = if ($SideBySide) { 'dist\side-by-side' } else { 'dist' }
    New-Item -ItemType Directory -Force -Path $packageDir | Out-Null
    $package = Join-Path $packageDir 'DeskTwill.exe'
    Copy-Item -LiteralPath 'target\release\desktwill.exe' -Destination $package -Force
    Get-FileHash -Algorithm SHA256 -LiteralPath $package
}
finally {
    if ($ownsTestMutex) { $testMutex.ReleaseMutex() }
    if ($testMutex) { $testMutex.Dispose() }
    foreach ($name in $previous.Keys) {
        [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process')
    }
    Pop-Location
}
