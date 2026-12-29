# Called only by the verified worker in scripts/check-launch.ps1. Stdout is
# reserved for gpui-mcp's JSON-RPC responses. Don't touch the release target.
param([Parameter(Mandatory)][string]$TestDesktop)
$ErrorActionPreference = 'Stop'
[DeskTwillTestDesktop]::Verify($TestDesktop)
$root = Split-Path -Parent $PSScriptRoot
$cache = Join-Path $root '.local'
New-Item -ItemType Directory -Path $cache -Force | Out-Null
$env:RUSTUP_HOME = Join-Path $cache 'rustup'
$env:CARGO_HOME = Join-Path $cache 'cargo'
$env:CARGO_TARGET_DIR = Join-Path $cache 'mcp-target'
$env:CARGO_NET_GIT_FETCH_WITH_CLI = 'true'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:TMP = $env:TEMP = $cache
& "$root\scripts\toolchain.ps1"
$tools = Join-Path $cache 'mcp-tools'
$serverExe = Join-Path $tools 'bin\gpui-mcp.exe'
$manifest = Join-Path $PSScriptRoot 'Cargo.toml'
$source = Select-String -LiteralPath $manifest -Pattern '^gpui-mcp = \{ git = "([^"]+)", rev = "([0-9a-f]{40})"'
if (-not $source) { throw 'Expected a pinned gpui-mcp revision' }
$git = $source.Matches[0].Groups[1].Value
$rev = $source.Matches[0].Groups[2].Value
if (-not (Test-Path -LiteralPath $serverExe) -or
    -not (Test-Path -LiteralPath "$tools\.crates.toml") -or
    -not (Select-String -LiteralPath "$tools\.crates.toml" -SimpleMatch "git+${git}?rev=$rev#$rev" -Quiet)) {
    & cargo install --git $git --rev $rev --locked --debug --root $tools gpui-mcp-server | Out-Null
    if ($LASTEXITCODE) { throw 'Could not install the pinned gpui-mcp server' }
}

# Always ask Cargo for the actual artifact. A cached glob can select a stale
# test executable after a toolchain or dependency change.
function New-DeskTwillFixture {
    [DeskTwillTestDesktop]::Verify($TestDesktop)
    $artifact = & cargo build --manifest-path $manifest --test desktwill-mcp --locked --quiet --message-format=json-render-diagnostics |
        Where-Object { $_ -match '"executable":"[^"]+' } | ForEach-Object { ConvertFrom-Json $_ } |
        Where-Object { $_.target.name -eq 'desktwill-mcp' -and $_.target.kind -contains 'test' }
    if ($LASTEXITCODE -or -not $artifact.executable) { throw 'MCP fixture build failed' }
    # A running Windows executable is locked. Give each connection its own copy.
    $exe = Join-Path $session 'fixture.exe'
    Copy-Item -LiteralPath $artifact.executable -Destination $exe -Force
    [DeskTwillTestDesktop]::StartLauncher($TestDesktop, $exe)
}

$session = Join-Path $cache $TestDesktop
$env:DESKTWILL_TEST_DESKTOP = $TestDesktop
$env:DESKTWILL_MCP_DIR = Join-Path $session 'endpoints'
$artifacts = Join-Path $cache "mcp-artifacts\$TestDesktop"
$env:DESKTWILL_MCP_ARTIFACTS = $artifacts
New-Item -ItemType Directory -Path $session | Out-Null
New-Item -ItemType Directory -Path $env:DESKTWILL_MCP_DIR | Out-Null
$pipe = [IO.Pipes.AnonymousPipeServerStream]::new('Out', 'Inheritable')
$utf8 = [Text.UTF8Encoding]::new($false)
$reader = [IO.StreamReader]::new([Console]::OpenStandardInput(), $utf8)
$writer = [IO.StreamWriter]::new($pipe, $utf8)
$writer.AutoFlush = $true
$app = $server = $null
try {
    $server = [DeskTwillTestDesktop]::StartMcpServer($TestDesktop, $serverExe, $env:DESKTWILL_MCP_DIR, $artifacts, $pipe)
    $pipe.DisposeLocalCopyOfClientHandle()
    # Initializing Codex or listing tools must not launch a test window.
    while ($null -ne ($line = $reader.ReadLine())) {
        [DeskTwillTestDesktop]::Verify($TestDesktop)
        if (($null -eq $app -or $app.HasExited) -and ($line | ConvertFrom-Json).method -eq 'tools/call') {
            if ($app) { $app.Dispose(); $app = $null }
            $app = New-DeskTwillFixture
            $ready = $false
            for ($i = 0; $i -lt 150 -and -not $app.HasExited; $i++) {
                $hwnd = [DeskTwillLaunch]::Window($app.Id)
                if ($hwnd -ne [IntPtr]::Zero -and (Get-ChildItem -LiteralPath $env:DESKTWILL_MCP_DIR -Filter "desktwill-$($app.Id)-*.json")) {
                    [DeskTwillTestDesktop]::VerifyWindow($TestDesktop, $hwnd, $app.Id)
                    [void][DeskTwillLaunch]::ShowWindowAsync($hwnd, 4)
                    $ready = $true
                    break
                }
                Start-Sleep -Milliseconds 100
            }
            if (-not $ready) { throw 'MCP fixture failed to open' }
        }
        $writer.WriteLine($line)
    }
} finally {
    $pipe.Dispose()
    $reader.Dispose()
    if ($server) {
        if (-not $server.WaitForExit(3000)) { $server.Kill(); $server.WaitForExit() }
        $server.Dispose()
    }
    if ($app) {
        if (-not $app.HasExited) {
            $hwnd = [DeskTwillLaunch]::Window($app.Id)
            try {
                if ($hwnd -ne [IntPtr]::Zero) {
                    [DeskTwillTestDesktop]::VerifyWindow($TestDesktop, $hwnd, $app.Id)
                    [void][DeskTwillLaunch]::PostMessage($hwnd, 16, [IntPtr]::Zero, [IntPtr]::Zero)
                }
            } finally {
                if (-not $app.WaitForExit(3000)) { $app.Kill(); $app.WaitForExit() }
            }
        }
        $app.Dispose()
    }
    # Only this worker's private session, including any stale endpoint secrets.
    if ($TestDesktop -cmatch '^DeskTwill-Test-[a-f0-9]{32}$' -and
        (Resolve-Path -LiteralPath $session).Path -eq "$cache\$TestDesktop") {
        Remove-Item -LiteralPath $session -Recurse -Force
        if ((Test-Path -LiteralPath $artifacts) -and -not (Get-ChildItem -LiteralPath $artifacts -Force)) {
            [IO.Directory]::Delete($artifacts)
        }
    }
}
