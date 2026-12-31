# Online audit only. Do not float release inputs or mutate either lockfile.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
function Get-DeskTwillUpstreamText([string]$Url) {
    $content = & "$env:SystemRoot\System32\curl.exe" -q -fsSL --proto '=https' --retry 2 --max-time 30 $Url
    if ($LASTEXITCODE) { throw "Cannot check $Url" }
    $content -join "`n"
}
function Get-DeskTwillPin([string]$File, [string]$Pattern) {
    $found = [regex]::Match((Get-Content -Raw -LiteralPath (Join-Path $root $File)), $Pattern)
    if (!$found.Success) { throw "Missing pin in $File for $Pattern" }
    $found.Groups[1].Value
}
function Test-DeskTwillVersion([string]$Name, [string]$Pinned, [string]$Latest) {
    if (!$Latest -or !$Pinned -or $Pinned -ne $Latest) { throw "$Name pinned to $Pinned, upstream reports $Latest" }
    "$Name $Pinned"
}
$stable = Get-DeskTwillUpstreamText 'https://static.rust-lang.org/dist/channel-rust-stable.toml'
$rust = [regex]::Match($stable, '\[pkg\.rust\]\s+version = "([0-9.]+)').Groups[1].Value
Test-DeskTwillVersion 'Rust/Cargo' (Get-DeskTwillPin 'rust-toolchain.toml' 'channel = "([^"]+)"') $rust
$manager = Get-DeskTwillUpstreamText 'https://static.rust-lang.org/rustup/release-stable.toml'
Test-DeskTwillVersion 'rustup' (Get-DeskTwillPin 'scripts/toolchain.ps1' "version = '([^']+)'") ([regex]::Match($manager,"(?m)^version = '([^']+)'").Groups[1].Value)
foreach ($crate in @('gpui','gpui_platform','embed-resource','zip','sha2','flate2','image','png','resvg')) {
    $path = if ($crate.Length -eq 3) { '3/' + $crate.Substring(0,1) + '/' + $crate }
    else { $crate.Substring(0,2) + '/' + $crate.Substring(2,2) + '/' + $crate }
    $index = Get-DeskTwillUpstreamText "https://index.crates.io/$path"
    $latest = ($index -split "`n" | ForEach-Object { ConvertFrom-Json -InputObject $_ } |
        Where-Object { !$_.yanked -and $_.vers -match '^\d+\.\d+\.\d+$' } |
        Sort-Object { [version]$_.vers } | Select-Object -Last 1).vers
    foreach ($lock in @('Cargo.lock','mcp/Cargo.lock')) {
        if ($lock -eq 'mcp/Cargo.lock' -and $crate -eq 'embed-resource') { continue }
        $pin = Get-DeskTwillPin $lock ('name = "' + $crate + '"\s+version = "([^"]+)"')
        if ($crate -eq 'resvg') {
            # GPUI pins a separate renderer. Verify our direct dependency.
            $manifest = $lock.Replace('Cargo.lock','Cargo.toml')
            $pin = Get-DeskTwillPin $manifest 'resvg = \{ version = "=([^"]+)"'
            $locked = Get-DeskTwillPin $lock '"resvg ([0-9.]+)"'
            Test-DeskTwillVersion "$manifest resvg" $pin $locked
        }
        Test-DeskTwillVersion "$lock $crate" $pin $latest
    }
}
$builds = 'https://www.gyan.dev/ffmpeg/builds'
Test-DeskTwillVersion 'FFmpeg' (Get-DeskTwillPin 'scripts/ffmpeg.rs' 'VERSION: &str = "([^"]+)"') (Get-DeskTwillUpstreamText "$builds/release-version").Trim()
Test-DeskTwillVersion 'FFmpeg SHA256' (Get-DeskTwillPin 'scripts/ffmpeg.rs' 'SHA256: &str = "([^"]+)"') (Get-DeskTwillUpstreamText "$builds/ffmpeg-release-essentials.zip.sha256").Trim()
$head = & git ls-remote https://github.com/themixednuts/gpui-mcp.git HEAD
if ($LASTEXITCODE) { throw 'Cannot check gpui-mcp' }
Test-DeskTwillVersion 'gpui-mcp fixture' (Get-DeskTwillPin 'mcp/Cargo.toml' 'gpui-mcp = .*?rev = "([0-9a-f]+)"') ($head -split '\s+')[0]
