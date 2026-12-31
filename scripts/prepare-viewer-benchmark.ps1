# Optional photo fixtures. The normal build never downloads these files.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$dir = Join-Path (Split-Path -Parent $PSScriptRoot) '.local\tile-lab'
New-Item -ItemType Directory -Path $dir -Force | Out-Null

function Get-DeskTwillPhotoFixture {
    param([string]$Name, [string]$Source, [string]$Sha256)
    $file = Join-Path $dir $Name
    if (Test-Path -LiteralPath $file) {
        if ((Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash -ne $Sha256) {
            throw "Existing file has a different hash. Left unchanged: $file"
        }
    } else {
        $download = Join-Path $dir ([Guid]::NewGuid().ToString('N') + '.download')
        try {
            Invoke-WebRequest -Uri $Source -UseBasicParsing -OutFile $download
            if ((Get-FileHash -Algorithm SHA256 -LiteralPath $download).Hash -ne $Sha256) {
                throw "Unexpected SHA256 for $Name"
            }
            [IO.File]::Move($download, $file)
        } finally {
            if (Test-Path -LiteralPath $download) { Remove-Item -LiteralPath $download }
        }
    }
    "Verified $Name ($Sha256)"
}

Get-DeskTwillPhotoFixture 'iss.jpg' `
    'https://images-assets.nasa.gov/image/iss072e097446/iss072e097446~orig.jpg' `
    '3508A495DCC18EA5DBA93AD342CB93E94498478655E0E35169A6B48C15C889E1'
Get-DeskTwillPhotoFixture 'earth.jpg' `
    'https://assets.science.nasa.gov/content/dam/science/esd/eo/images/bmng/bmng-topography-bathymetry/january/world.topo.bathy.200401.3x21600x10800.jpg' `
    '5DBB5F101C3336F260506DCD574AABA4D5E9AF2FF8533161367098AFFEA86408'
Get-DeskTwillPhotoFixture 'venus.png' `
    'https://assets.science.nasa.gov/content/dam/science/cds/svs/a020000/a020300/a020351/DAVINCI_Poster.png' `
    '55D71FBB3A28832F131971D00D5F8C91D215DF2710E07242FE3EA484734BF138'
