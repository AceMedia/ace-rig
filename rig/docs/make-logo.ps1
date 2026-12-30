# Builds the Ace Rig mark: the Ace Pixel blackletter A spliced in bands with the acemedia.host block A.
param([string]$Out)
$sp = 'C:\Users\Shane\AppData\Local\Temp\claude\s\543662981153\scratchpad'
Add-Type -AssemblyName System.Drawing
$N = 48
function Read-Cells([string]$file, [int]$maxX) {
  $s = Get-Content $file -Raw; $set = @{}
  foreach ($m in [regex]::Matches($s, 'M\s*([\d.]+) ([\d.]+)h([\d.]+)v([\d.]+)')) {
    $x=[int][double]$m.Groups[1].Value; $y=[int][double]$m.Groups[2].Value; $w=[int][double]$m.Groups[3].Value; $h=[int][double]$m.Groups[4].Value
    for ($i=$x; $i -lt $x+$w; $i++) { for ($j=$y; $j -lt $y+$h; $j++) { if ($i -le $maxX) { $set["$i,$j"] = 1 } } }
  }
  $set
}
$font = Read-Cells "$sp\kit\font-brand.svg" 32      # blackletter A: x 2..32, y 2..37
$hostA = Read-Cells "$sp\host\ace-host-wordmark.svg" 32  # block A: x 0..32, y 0..29
function In-Font($x,$y) { $font.ContainsKey("$($x-7),$($y-4)") }     # drawn at x 9..39, y 6..41
function In-Host($x,$y) { $hostA.ContainsKey("$($x-8),$($y-9)") }    # drawn at x 8..40, y 9..38
# Bands of rows: which A shows, and how far the band slips sideways.
$bands = @( @(0,14,'F',0), @(15,17,'H',3), @(18,23,'F',0), @(24,29,'H',0), @(30,35,'F',-2), @(36,38,'H',2), @(39,47,'F',0) )
$ink=[System.Drawing.Color]::FromArgb(238,238,240); $orange=[System.Drawing.Color]::FromArgb(243,149,16); $blue=[System.Drawing.Color]::FromArgb(51,102,153); $pink=[System.Drawing.Color]::FromArgb(255,79,216)
$grid = New-Object 'System.Drawing.Color[,]' $N,$N
foreach ($b in $bands) { for ($y=$b[0]; $y -le $b[1]; $y++) { for ($x=0; $x -lt $N; $x++) {
  $sx = $x - $b[3]
  $main = if ($b[2] -eq 'F') { In-Font $sx $y } else { In-Host $sx $y }
  $other = if ($b[2] -eq 'F') { In-Host ($x-2) $y } else { In-Font ($x+2) $y }
  $edge = if ($b[2] -eq 'F') { In-Font ($sx+1) $y } else { In-Host ($sx+2) $y }
  if ($main) { $grid[$x,$y] = $(if ($b[2] -eq 'F') { $ink } else { $orange }) }
  elseif ($b[3] -ne 0 -and $edge) { $grid[$x,$y] = $pink }
  elseif ($b[3] -ne 0 -and $other) { $grid[$x,$y] = $blue }
} } }
function Save-Mark([int]$px, [bool]$tile, [string]$file) {
  $k = $px / $N; $bmp = [System.Drawing.Bitmap]::new($px,$px); $g = [System.Drawing.Graphics]::FromImage($bmp)
  if ($tile) {
    $g.SmoothingMode = 'AntiAlias'; $r = [int]($px*0.2); $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    $p.AddArc(0,0,$r*2,$r*2,180,90); $p.AddArc($px-$r*2,0,$r*2,$r*2,270,90); $p.AddArc($px-$r*2,$px-$r*2,$r*2,$r*2,0,90); $p.AddArc(0,$px-$r*2,$r*2,$r*2,90,90); $p.CloseFigure()
    $br=[System.Drawing.SolidBrush]::new([System.Drawing.Color]::FromArgb(26,27,30)); $g.FillPath($br,$p); $br.Dispose(); $g.SmoothingMode = 'None'
  }
  for ($y=0; $y -lt $N; $y++) { for ($x=0; $x -lt $N; $x++) { $c = $grid[$x,$y]; if ($c.A -gt 0) {
    $br=[System.Drawing.SolidBrush]::new($c); $x0=[int][math]::Floor($x*$k); $y0=[int][math]::Floor($y*$k)
    $g.FillRectangle($br,$x0,$y0,[int][math]::Ceiling(($x+1)*$k)-$x0,[int][math]::Ceiling(($y+1)*$k)-$y0); $br.Dispose() } } }
  $g.Dispose(); $bmp.Save($file); $bmp.Dispose()
}
Save-Mark 96 $false "$Out\glyph.png"   # make-icons.mjs makes the app's icons from this one
Save-Mark 480 $true "$Out\logo-preview.png"
'done'
