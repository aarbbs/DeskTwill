[CmdletBinding()]
param([switch]$Stage)

# Produce independently publishable files. Never push to the remote or build the host.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$market = Join-Path $root 'market'
$out = Join-Path $market 'packages'
$history = Join-Path $market 'history'
$versionPattern = '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'
$utf8 = [Text.UTF8Encoding]::new($false)

# Keep one append-only release list per plugin. The sequence counts publications,
# including releases that users may skip. SemVer itself need not be consecutive.
function Write-DeskTwillReleaseHistory($Manifest) {
    $id = $Manifest.id
    $path = Join-Path $history "$id.json"
    $notes = @()
    if (Test-Path -LiteralPath $path) {
        $record = Get-Content -Raw -Encoding UTF8 -LiteralPath $path | ConvertFrom-Json
        if ($record.id -cne $id -or $record.schema -ne 1) { throw "Wrong release history for $id" }
        $notes = @($record.releases)
    }
    $last = $null
    $seen = @{}
    foreach ($note in $notes) {
        if ($note.sequence -ne ($seen.Count + 1) -or $note.version -cnotmatch $versionPattern -or
            ($last -and [version]$note.version -le [version]$last.version) -or
            $note.sha256 -cnotmatch '^[a-f0-9]{64}$' -or [string]::IsNullOrWhiteSpace($note.changes) -or
            $note.changes.Length -gt 80 -or $note.changes -match '\p{Cc}') {
            throw "Invalid or incomplete release history for $id"
        }
        $null = [datetime]::ParseExact($note.published, 'yyyy-MM-dd', [cultureinfo]::InvariantCulture)
        $seen[$note.version] = $note
        $last = $note
    }
    if ($last -and [version]$Manifest.version -lt [version]$last.version) { throw "Version rollback for $id" }
    if ($seen.ContainsKey($Manifest.version)) {
        if ($last.published -cne $Manifest.published -or $last.changes -cne $Manifest.changes -or
            $last.sha256 -cne $Manifest.sha256) { throw "Bump $id before modifying an existing release" }
    } else {
        $notes += [ordered]@{
            sequence = $notes.Count + 1
            version = $Manifest.version
            published = $Manifest.published
            changes = $Manifest.changes
            sha256 = $Manifest.sha256
        }
    }
    foreach ($file in Get-ChildItem -LiteralPath $out -Filter "$id-*.wasm" -File) {
        $version = $file.BaseName.Substring($id.Length + 1)
        if ($version -cnotmatch $versionPattern -or $version -ceq $Manifest.version) { continue }
        if (!$seen.ContainsKey($version) -or $seen[$version].sha256 -ne (Get-FileHash -LiteralPath $file.FullName).Hash) {
            throw "Missing or mismatched release notes for $($file.Name)"
        }
    }
    $json = ([ordered]@{ schema = 1; id = $id; releases = $notes } | ConvertTo-Json -Depth 5) + [Environment]::NewLine
    if ($utf8.GetByteCount($json) -gt 1MB) { throw "Release history for $id exceeds 1 MiB" }
    [IO.File]::WriteAllText($path, $json, $utf8)
}
$cache = Join-Path $root '.local'
$previous = $env:RUSTUP_HOME
$previousPath = $env:PATH
Push-Location -LiteralPath $root
try {
    $env:RUSTUP_HOME = Join-Path $cache 'rustup'
    New-Item -ItemType Directory -Force -Path $out, $cache, $history | Out-Null
    & "$PSScriptRoot\toolchain.ps1"
    $sources = Join-Path $market 'src'
    New-Item -ItemType Directory -Force -Path $sources | Out-Null
    $plugins = @(Get-ChildItem -LiteralPath $sources -Directory | Sort-Object Name)
    if ($plugins.Count) {
        & rustup target add wasm32-unknown-unknown
        if ($LASTEXITCODE) { throw 'Failed to install the Rust WebAssembly target' }
    }
    $entries = @(foreach ($src in $plugins) {
        $meta = Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $src.FullName 'plugin.json') | ConvertFrom-Json
        if ($meta.id -cne $src.Name -or $meta.id -cnotmatch '^[a-z][a-z0-9-]{0,47}$' -or
            $meta.id -in @('capture','notes','clipboard') -or $meta.api -ne 2 -or
            $meta.version -cnotmatch $versionPattern -or
            !$meta.name -or !$meta.description -or [string]::IsNullOrWhiteSpace($meta.changes) -or $meta.changes -match '\p{Cc}' -or
            $meta.name.Length -gt 24 -or $meta.description.Length -gt 80 -or $meta.changes.Length -gt 80) {
            throw "Invalid manifest for $($src.Name)"
        }
        $null = [datetime]::ParseExact($meta.published, 'yyyy-MM-dd', [cultureinfo]::InvariantCulture)
        $name = "$($meta.id)-$($meta.version).wasm"
        $target = Join-Path $out $name
        $temp = Join-Path $cache ("plugin-" + [Guid]::NewGuid().ToString('N') + '.wasm')
        try {
            & rustc --edition=2024 --crate-type=cdylib --target=wasm32-unknown-unknown --crate-name plugin -C opt-level=s -C panic=abort -C strip=symbols -o $temp (Join-Path $src.FullName 'lib.rs')
            if ($LASTEXITCODE) { throw "Could not compile $name" }
            if ((Get-Item -LiteralPath $temp).Length -gt 1MB) { throw "Oversized package $name" }
            $sha = (Get-FileHash -LiteralPath $temp -Algorithm SHA256).Hash.ToLowerInvariant()
            if (Test-Path -LiteralPath $target) {
                if ((Get-FileHash -LiteralPath $target).Hash -ne $sha) { throw "Bump the plugin version before replacing $name" }
            }
            $meta | Add-Member -NotePropertyName sha256 -NotePropertyValue $sha
            Write-DeskTwillReleaseHistory $meta
            if (!(Test-Path -LiteralPath $target)) { Copy-Item -LiteralPath $temp -Destination $target }
            $meta
        } finally {
            if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp }
        }
    })
    $index = [ordered]@{ schema = 1; plugins = $entries } | ConvertTo-Json -Depth 5
    [IO.File]::WriteAllText((Join-Path $market 'index.json'), $index + [Environment]::NewLine, [Text.UTF8Encoding]::new($false))
    if ($Stage) {
        $local = Join-Path $root 'dist\market'
        $files = Join-Path $local 'packages'
        $logs = Join-Path $local 'history'
        New-Item -ItemType Directory -Force -Path $files, $logs | Out-Null
        foreach ($item in $entries) {
            Copy-Item -LiteralPath (Join-Path $out "$($item.id)-$($item.version).wasm") -Destination $files
            Copy-Item -LiteralPath (Join-Path $history "$($item.id).json") -Destination $logs
        }
        Copy-Item -LiteralPath (Join-Path $market 'index.json') -Destination $local
    }
    $entries | Select-Object id, version, api, sha256
} finally {
    $env:RUSTUP_HOME = $previous
    $env:PATH = $previousPath
    Pop-Location
}
