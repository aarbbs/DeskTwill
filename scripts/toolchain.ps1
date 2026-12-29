# Called by the main, plugin and MCP builds after setting project-local RUSTUP_HOME.
$ErrorActionPreference = 'Stop'
$version = '1.29.4'
$sha256 = '0dc87b5146cae6cc2f7dd73ba0c44d5937cdbb50b3937d6a5bb3b9a8f303876b'
$root = Split-Path -Parent $PSScriptRoot
$folder = Join-Path $root ".local\rustup-$version"
$manager = Join-Path $folder 'rustup.exe'
if (-not (Test-Path -LiteralPath $manager)) {
    New-Item -ItemType Directory -Force -Path $folder | Out-Null
    $url = "https://static.rust-lang.org/rustup/archive/$version/x86_64-pc-windows-msvc/rustup-init.exe"
    $download = Join-Path $folder ([guid]::NewGuid().ToString('N') + '.tmp')
    try {
        & "$env:SystemRoot\System32\curl.exe" -q -fsSL --proto '=https' --retry 2 -o $download $url
        if ($LASTEXITCODE -or (Get-FileHash -LiteralPath $download).Hash -ne $sha256) {
            throw "Cannot verify rustup $version"
        }
        Move-Item -LiteralPath $download -Destination $manager
    } finally {
        if (Test-Path -LiteralPath $download) { Remove-Item -LiteralPath $download }
    }
}
if ((Get-FileHash -LiteralPath $manager).Hash -ne $sha256) { throw "Unexpected rustup binary at $manager" }
$channel = (Select-String -LiteralPath "$root\rust-toolchain.toml" -Pattern '^channel\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$toolchain = "$channel-x86_64-pc-windows-msvc"
$bin = Join-Path $env:RUSTUP_HOME "toolchains\$toolchain\bin"
if (-not (Test-Path -LiteralPath "$bin\cargo.exe")) {
    & $manager toolchain install $toolchain --profile minimal --component rustfmt,clippy --no-self-update
    if ($LASTEXITCODE) { throw "Cannot install $toolchain" }
}
$env:PATH = "$bin;$folder;$env:PATH"
