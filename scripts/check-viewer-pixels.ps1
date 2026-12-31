# Compare the 96 DPI large-file test's owned GPUI frame with the PNG source.
# Run after -ViewerBenchmark, outside the measured process. No screen access.
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationCore
$root = Split-Path -Parent $PSScriptRoot
$width = 1040
$height = 626
function Get-DeskTwillRegionHash {
    param([string]$File, [int]$ExpectedWidth, [int]$ExpectedHeight, [int]$Left, [int]$Top)
    $inputFile = [IO.File]::OpenRead((Join-Path $root $File))
    $hash = [Security.Cryptography.SHA256]::Create()
    try {
        $decoder = [Windows.Media.Imaging.PngBitmapDecoder]::new(
            $inputFile, [Windows.Media.Imaging.BitmapCreateOptions]::IgnoreColorProfile,
            [Windows.Media.Imaging.BitmapCacheOption]::None)
        $image = $decoder.Frames[0]
        if ($image.PixelWidth -ne $ExpectedWidth -or $image.PixelHeight -ne $ExpectedHeight) {
            throw "Unexpected dimensions of $File. Use the original NASA poster and the 1280x864 test at 96 DPI."
        }
        $pixels = [Windows.Media.Imaging.FormatConvertedBitmap]::new(
            $image, [Windows.Media.PixelFormats]::Rgb24, $null, 0)
        $bytes = [byte[]]::new($width * $height * 3)
        $pixels.CopyPixels([Windows.Int32Rect]::new($Left, $Top, $width, $height), $bytes, $width * 3, 0)
        [BitConverter]::ToString($hash.ComputeHash($bytes)).Replace('-', '')
    } finally {
        $inputFile.Dispose()
        $hash.Dispose()
    }
}

# The 1056 x 642 viewport starts at (204,126). Exclude the outer 8 pixels
# to avoid the toolbar and rounded corners, retaining all interior tile seams.
$expected = Get-DeskTwillRegionHash '.local\tile-lab\venus.png' 21600 11206 10280 5290
$actual = Get-DeskTwillRegionHash '.local\previews\bench-venus-1.png' 1280 864 212 134
if ($actual -ne $expected) { throw "RGB mismatch. Expected $expected, found $actual" }
"1:1 PNG matched $($width*$height) pixels across tile boundaries. SHA256 $actual"
