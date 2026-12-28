param([switch]$Force)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$outDir = Join-Path $root '.local\mcp-dsh'
$exe = Join-Path $outDir 'DeskTwillTestHost.exe'

# Keep the checkout-specific paths out of source control.
$patch = Join-Path $PSScriptRoot 'dsh-bundle\cordis.patch.yml'
$template = [IO.File]::ReadAllText("$patch.in")
$yaml = $template.Replace('{{ROOT}}', $root.Replace("'", "''"))
if (-not (Test-Path -LiteralPath $patch) -or $Force) {
    [IO.File]::WriteAllText($patch, $yaml, [Text.UTF8Encoding]::new($false))
} elseif ([IO.File]::ReadAllText($patch).Trim() -ne $yaml.Trim()) {
    Write-Warning 'Existing bundle configuration retained. Use -Force to regenerate it for this checkout.'
}
$sources = @(
    (Join-Path $PSScriptRoot 'TestDesktopHost.cs'),
    (Join-Path $root 'scripts\TestDesktop.cs')
)
$newest = ($sources | ForEach-Object { (Get-Item -LiteralPath $_).LastWriteTimeUtc } |
    Measure-Object -Maximum).Maximum

if (-not $Force -and (Test-Path -LiteralPath $exe) -and
    (Get-Item -LiteralPath $exe).LastWriteTimeUtc -ge $newest) {
    "Up to date: $exe"
    return
}

New-Item -ItemType Directory -Path $outDir -Force | Out-Null
$csc = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (-not (Test-Path -LiteralPath $csc)) { throw "C# compiler not found: $csc" }

& $csc /nologo /platform:x64 /optimize+ "/out:$exe" $sources
if ($LASTEXITCODE) { throw "Host build failed with exit code $LASTEXITCODE" }
"Built $exe"
