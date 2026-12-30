# Draws every built-in picture in art/generate.html with headless Edge, then shrinks each one to
# 256 colours (art/Shrink.cs). Pictures have no words in them, so every language shares them.
#   art/photos/<name>.png   short-break pictures
#   art/long/<name>.png     long-break pictures
# Usage: powershell -File art\render.ps1 [-Sheet <png>]
param([string]$Sheet)
Add-Type -AssemblyName System.Drawing
$art = Split-Path $MyInvocation.MyCommand.Path
Add-Type -ReferencedAssemblies System.Drawing -Path (Join-Path $art 'Shrink.cs')
$edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
$page = ([Uri](Join-Path $art 'generate.html')).AbsoluteUri
$profile = Join-Path $env:TEMP 'standup-render-profile'

$short = 'dog01', 'dog02', 'dog03', 'dog04', 'dog06', 'baby01', 'baby02', 'baby03', 'baby04', 'babydog01', 'babydog02',
         'cat01', 'cat02', 'cat03', 'cat04', 'cat05', 'babycat01', 'baby05', 'baby06', 'dog07', 'dog08', 'hamster01', 'penguin01'
$long = 'jumping-jacks', 'push-ups', 'side-stretch', 'jogging', 'barbell', 'squats'

function Draw([string]$hash, [string]$out) {
    New-Item -ItemType Directory -Force (Split-Path $out) | Out-Null
    $p = Start-Process -FilePath $edge -PassThru -WindowStyle Hidden -ArgumentList @(
        '--headless=new', '--disable-gpu', '--hide-scrollbars', '--no-first-run',
        "--user-data-dir=`"$profile`"", '--force-device-scale-factor=1',
        '--window-size=1200,740', "--screenshot=`"$out`"", "`"$page#$hash`"")
    if (-not $p.WaitForExit(30000)) { $p.Kill(); "timeout $hash" }
    [void][Shrink]::ToPalette($out)
    $script:drawn += $out
}

$script:drawn = @()
# Start clean, so pictures that are no longer drawn don't linger.
Remove-Item -Recurse -Force (Join-Path $art 'photos'), (Join-Path $art 'long') -ErrorAction SilentlyContinue
for ($i = 1; $i -le $short.Count; $i++) {
    Draw "$i" (Join-Path $art "photos\$($short[$i - 1]).png")
}
for ($i = 1; $i -le $long.Count; $i++) { Draw "L$i" (Join-Path $art "long\$($long[$i - 1]).png") }

$kb = [Math]::Round(($script:drawn | ForEach-Object { (Get-Item $_).Length } | Measure-Object -Sum).Sum / 1KB)
"$($script:drawn.Count) pictures, $kb KB in all"

if ($Sheet) {
    # Everything at a glance, 6 across, for checking by eye.
    $rows = [Math]::Ceiling($script:drawn.Count / 6)
    $bmp = New-Object System.Drawing.Bitmap 1800, (186 * $rows)
    $g = [System.Drawing.Graphics]::FromImage($bmp); $g.Clear([System.Drawing.Color]::White)
    for ($k = 0; $k -lt $script:drawn.Count; $k++) {
        $img = [System.Drawing.Image]::FromFile($script:drawn[$k])
        $g.DrawImage($img, ($k % 6) * 300, [Math]::Floor($k / 6) * 186, 296, 183); $img.Dispose()
    }
    $bmp.Save($Sheet); $g.Dispose(); $bmp.Dispose()
}
