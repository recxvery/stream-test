param(
    [string]$Csv = (Join-Path $PSScriptRoot "results\results.csv"),
    [string]$Out = (Join-Path $PSScriptRoot "results\benchmark.svg")
)

$ErrorActionPreference = "Stop"
[System.Threading.Thread]::CurrentThread.CurrentCulture = [System.Globalization.CultureInfo]::InvariantCulture

if (-not (Test-Path $Csv)) { throw "missing $Csv" }
$rows = Import-Csv $Csv | Where-Object { $_.run -eq "median" }
if (-not $rows) { throw "no median rows in $Csv" }

$scenarios = @("S1", "S2", "S3", "S4")
$versions = @("Go", "Rust")
$colors = @{ Go = "#2f6fb3"; Rust = "#d9822b" }

$width = 960
$panelH = 300
$top = 50
$left = 70
$plotW = $width - $left - 30
$plotH = $panelH - 90
$groupW = $plotW / $scenarios.Count
$barW = [math]::Min(72, $groupW / 3)

function Svg-Escape([string]$s) {
    return $s.Replace("&", "&amp;").Replace("<", "&lt;").Replace(">", "&gt;")
}

function Add-Panel([System.Text.StringBuilder]$sb, [string]$title, [string]$metric, [double]$y0) {
    $vals = @()
    foreach ($sc in $scenarios) {
        foreach ($v in $versions) {
            $r = $rows | Where-Object { $_.scenario -eq $sc -and $_.version -eq $v } | Select-Object -First 1
            $vals += [double]($r.$metric)
        }
    }
    $max = ($vals | Measure-Object -Maximum).Maximum
    if ($max -le 0) { $max = 1 }
    $scaleMax = $max * 1.2

    [void]$sb.AppendLine("<text x=""$left"" y=""$($y0 + 22)"" font-size=""18"" font-weight=""bold"">$(Svg-Escape $title)</text>")
    $axisY = $y0 + $top + $plotH
    [void]$sb.AppendLine("<line x1=""$left"" y1=""$axisY"" x2=""$($left + $plotW)"" y2=""$axisY"" stroke=""#444""/>")
    [void]$sb.AppendLine("<line x1=""$left"" y1=""$($y0 + $top)"" x2=""$left"" y2=""$axisY"" stroke=""#444""/>")
    for ($g = 0; $g -le 4; $g++) {
        $val = $scaleMax * $g / 4
        $y = $axisY - ($plotH * $g / 4)
        [void]$sb.AppendLine("<line x1=""$left"" y1=""$y"" x2=""$($left + $plotW)"" y2=""$y"" stroke=""#e5e5e5""/>")
        [void]$sb.AppendLine("<text x=""$($left - 8)"" y=""$($y + 4)"" text-anchor=""end"" font-size=""11"" fill=""#555"">$([math]::Round($val,1))</text>")
    }
    for ($i = 0; $i -lt $scenarios.Count; $i++) {
        $sc = $scenarios[$i]
        $cx = $left + $groupW * $i + $groupW / 2
        [void]$sb.AppendLine("<text x=""$cx"" y=""$($axisY + 20)"" text-anchor=""middle"" font-size=""13"">$sc</text>")
        $x0 = $cx - $barW - 4
        foreach ($v in $versions) {
            $r = $rows | Where-Object { $_.scenario -eq $sc -and $_.version -eq $v } | Select-Object -First 1
            $val = [double]($r.$metric)
            $h = $plotH * $val / $scaleMax
            $x = if ($v -eq "Go") { $cx - $barW - 3 } else { $cx + 3 }
            $y = $axisY - $h
            [void]$sb.AppendLine("<rect x=""$x"" y=""$y"" width=""$barW"" height=""$h"" fill=""$($colors[$v])""/>")
            [void]$sb.AppendLine("<text x=""$($x + $barW/2)"" y=""$($y - 4)"" text-anchor=""middle"" font-size=""10"" fill=""#333"">$([math]::Round($val,1))</text>")
        }
    }
}

$sb = [System.Text.StringBuilder]::new()
[void]$sb.AppendLine("<svg xmlns=""http://www.w3.org/2000/svg"" width=""$width"" height=""700"" viewBox=""0 0 $width 700"" font-family=""Segoe UI, Arial, sans-serif"">")
[void]$sb.AppendLine("<rect width=""100%"" height=""100%"" fill=""white""/>")
[void]$sb.AppendLine("<text x=""$left"" y=""30"" font-size=""22"" font-weight=""bold"">Go vs Rust: медианы по сценариям</text>")
[void]$sb.AppendLine("<rect x=""$($width-190)"" y=""16"" width=""16"" height=""16"" fill=""$($colors['Go'])""/><text x=""$($width-168)"" y=""29"" font-size=""13"">Go</text>")
[void]$sb.AppendLine("<rect x=""$($width-120)"" y=""16"" width=""16"" height=""16"" fill=""$($colors['Rust'])""/><text x=""$($width-98)"" y=""29"" font-size=""13"">Rust</text>")
Add-Panel $sb "Средний CPU, % одного ядра" "avg_cpu_pct" 45
Add-Panel $sb "Пиковый RSS, МБ" "peak_rss_mb" 360
[void]$sb.AppendLine("</svg>")
$sb.ToString() | Set-Content $Out -Encoding UTF8
Write-Host "wrote $Out"
