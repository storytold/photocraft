param([Parameter(Mandatory)][string]$OutputPath)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class CorelEmfLocalTest {
    [DllImport("user32.dll")] public static extern bool OpenClipboard(IntPtr owner);
    [DllImport("user32.dll")] public static extern bool CloseClipboard();
    [DllImport("user32.dll")] public static extern IntPtr GetClipboardData(uint format);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern uint RegisterClipboardFormat(string name);
    [DllImport("user32.dll")] public static extern bool IsClipboardFormatAvailable(uint format);
    [DllImport("gdi32.dll")] public static extern uint GetEnhMetaFileBits(IntPtr metafile, uint size, IntPtr data);
}
'@

function Render-Matte($metafile, $width, $height, $matte) {
    $large = [Drawing.Bitmap]::new(4 * $width, 4 * $height)
    $graphics = [Drawing.Graphics]::FromImage($large)
    $small = [Drawing.Bitmap]::new($width, $height)
    $output = [Drawing.Graphics]::FromImage($small)
    try {
        $graphics.Clear($matte)
        $graphics.DrawImage($metafile, [Drawing.Rectangle]::new(0, 0, $large.Width, $large.Height))
        $output.InterpolationMode = [Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        $output.PixelOffsetMode = [Drawing.Drawing2D.PixelOffsetMode]::Half
        $output.DrawImage($large, [Drawing.Rectangle]::new(0, 0, $width, $height))
        return $small
    } catch {
        $small.Dispose()
        throw
    } finally {
        $output.Dispose()
        $graphics.Dispose()
        $large.Dispose()
    }
}

if (![CorelEmfLocalTest]::OpenClipboard([IntPtr]::Zero)) { throw 'Clipboard indisponibil.' }
try {
    $corel64 = [CorelEmfLocalTest]::RegisterClipboardFormat('Corel 64-bit Presentation Exchange Data')
    $corel32 = [CorelEmfLocalTest]::RegisterClipboardFormat('Corel 32-bit Presentation Exchange Data')
    if (![CorelEmfLocalTest]::IsClipboardFormatAvailable($corel64) -and ![CorelEmfLocalTest]::IsClipboardFormatAvailable($corel32)) {
        throw 'Clipboardul nu conține o selecție CorelDRAW.'
    }
    $handle = [CorelEmfLocalTest]::GetClipboardData(14)
    if ($handle -eq [IntPtr]::Zero) { throw 'Clipboardul nu conține EMF.' }
    $length = [CorelEmfLocalTest]::GetEnhMetaFileBits($handle, 0, [IntPtr]::Zero)
    if ($length -eq 0 -or $length -gt 16777216) { throw 'Dimensiune EMF invalidă pentru probă.' }
    $ptr = [Runtime.InteropServices.Marshal]::AllocHGlobal([int]$length)
    try {
        if ([CorelEmfLocalTest]::GetEnhMetaFileBits($handle, $length, $ptr) -ne $length) { throw 'Citire EMF incompletă.' }
        $bytes = [byte[]]::new($length)
        [Runtime.InteropServices.Marshal]::Copy($ptr, $bytes, 0, $bytes.Length)
    } finally { [Runtime.InteropServices.Marshal]::FreeHGlobal($ptr) }
} finally { [void][CorelEmfLocalTest]::CloseClipboard() }

$source = [IO.MemoryStream]::new($bytes)
$metafile = [Drawing.Imaging.Metafile]::new($source)
try {
    if ($metafile.Width -le 0 -or $metafile.Height -le 0) { throw 'Dimensiuni EMF invalide.' }
    $scale = [Math]::Min(1.0, 768.0 / [Math]::Max($metafile.Width, $metafile.Height))
    $width = [Math]::Max(1, [int]($metafile.Width * $scale))
    $height = [Math]::Max(1, [int]($metafile.Height * $scale))
    $black = Render-Matte $metafile $width $height ([Drawing.Color]::Black)
    $white = Render-Matte $metafile $width $height ([Drawing.Color]::White)
    $result = [Drawing.Bitmap]::new($width, $height, [Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $transparent = 0
    $partial = 0
    $opaque = 0
    $opaqueWhite = 0
    try {
        for ($y = 0; $y -lt $height; $y++) {
            for ($x = 0; $x -lt $width; $x++) {
                $dark = $black.GetPixel($x, $y)
                $light = $white.GetPixel($x, $y)
                $alpha = [Math]::Clamp(255 - [int]((($light.R - $dark.R) + ($light.G - $dark.G) + ($light.B - $dark.B)) / 3.0), 0, 255)
                if ($alpha -eq 0) { $transparent++; continue }
                if ($alpha -eq 255) {
                    $opaque++
                    if ($dark.R -eq 255 -and $dark.G -eq 255 -and $dark.B -eq 255) { $opaqueWhite++ }
                } else { $partial++ }
                $r = [Math]::Min(255, [int](255.0 * $dark.R / $alpha))
                $g = [Math]::Min(255, [int](255.0 * $dark.G / $alpha))
                $b = [Math]::Min(255, [int](255.0 * $dark.B / $alpha))
                $result.SetPixel($x, $y, [Drawing.Color]::FromArgb($alpha, $r, $g, $b))
            }
        }
        $result.Save($OutputPath, [Drawing.Imaging.ImageFormat]::Png)
        [pscustomobject]@{ Width=$width; Height=$height; Transparent=$transparent; PartialAlpha=$partial; Opaque=$opaque; OpaqueWhite=$opaqueWhite }
        if (!$transparent -or !$partial -or !$opaque) { throw 'Proba nu confirmă simultan fundalul transparent, marginile antialias și conținutul opac.' }
    } finally {
        $result.Dispose()
        $white.Dispose()
        $black.Dispose()
    }
} finally {
    $metafile.Dispose()
    $source.Dispose()
}
