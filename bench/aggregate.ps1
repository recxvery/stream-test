param(
    [string]$Raw = (Join-Path $PSScriptRoot "results\raw"),
    [string]$OutDir = (Join-Path $PSScriptRoot "results")
)

$ErrorActionPreference = "Stop"
[System.Threading.Thread]::CurrentThread.CurrentCulture = [System.Globalization.CultureInfo]::InvariantCulture

function Get-Median([double[]]$values) {
    if ($values.Count -eq 0) { return 0 }
    $sorted = $values | Sort-Object
    $n = $sorted.Count
    if ($n % 2 -eq 1) { return [double]$sorted[[int](($n - 1) / 2)] }
    return ([double]$sorted[$n / 2 - 1] + [double]$sorted[$n / 2]) / 2
}

$rows = @()
Get-ChildItem $Raw -File -Filter "*.json" | Where-Object { $_.Name -notlike "*.meta.json" } | ForEach-Object {
    $name = $_.BaseName
    if ($name -notmatch "^(go|rust)-(s\d)-r(\d+)$") { return }
    $version = if ($Matches[1] -eq "go") { "Go" } else { "Rust" }
    $scenario = $Matches[2].ToUpper()
    $run = [int]$Matches[3]
    $b = Get-Content $_.FullName -Raw | ConvertFrom-Json
    $metaPath = Join-Path $Raw "$name.meta.json"
    $samples = @()
    if (Test-Path $metaPath) {
        $meta = Get-Content $metaPath -Raw | ConvertFrom-Json
        $samples = @($meta.samples)
    }
    $cpuValues = @($samples | ForEach-Object { [double]$_.cpu_pct })
    $rssValues = @($samples | ForEach-Object { [double]$_.rss_mb })
    $avgCpu = if ($cpuValues.Count) { ($cpuValues | Measure-Object -Average).Average } else { 0 }
    $peakCpu = if ($cpuValues.Count) { ($cpuValues | Measure-Object -Maximum).Maximum } else { 0 }
    $peakRss = if ($rssValues.Count) { ($rssValues | Measure-Object -Maximum).Maximum } else { 0 }
    $rows += [pscustomobject]@{
        Scenario = $scenario; Version = $version; Run = $run
        ThroughputMBps = [double]$b.throughput_mb_s
        AvgCPU = [double]$avgCpu; PeakCPU = [double]$peakCpu; PeakRSSMB = [double]$peakRss
        Disconnects = [int]$b.disconnects; Stalls = [int]$b.stalls
        P95ReadMs = [double]$b.p95_read_ms
        ActualSeconds = [double]$b.actual_seconds; TotalBytes = [int64]$b.total_bytes
        Streams = [int]$b.streams; Viewers = [int]$b.viewers; SlowViewers = [int]$b.slow_viewers
    }
}

$rows = $rows | Sort-Object Scenario, @{Expression={ if ($_.Version -eq "Go") {0} else {1} }}, Run
if ($rows.Count -eq 0) { throw "no raw results in $Raw" }

$medianRows = @()
foreach ($group in ($rows | Group-Object Scenario, Version)) {
    $g = $group.Group
    $medianRows += [pscustomobject]@{
        Scenario = $g[0].Scenario; Version = $g[0].Version; Run = "median"
        ThroughputMBps = [double](Get-Median @($g | ForEach-Object { $_.ThroughputMBps }))
        AvgCPU = [double](Get-Median @($g | ForEach-Object { $_.AvgCPU }))
        PeakCPU = [double](Get-Median @($g | ForEach-Object { $_.PeakCPU }))
        PeakRSSMB = [double](Get-Median @($g | ForEach-Object { $_.PeakRSSMB }))
        Disconnects = [int](Get-Median @($g | ForEach-Object { $_.Disconnects }))
        Stalls = [int](Get-Median @($g | ForEach-Object { $_.Stalls }))
        P95ReadMs = [double](Get-Median @($g | ForEach-Object { $_.P95ReadMs }))
        ActualSeconds = [double](Get-Median @($g | ForEach-Object { $_.ActualSeconds }))
        TotalBytes = [int64](Get-Median @($g | ForEach-Object { $_.TotalBytes }))
        Streams = [int]$g[0].Streams; Viewers = [int]$g[0].Viewers; SlowViewers = [int]$g[0].SlowViewers
    }
}

$export = @()
foreach ($r in $rows) {
    $export += [pscustomobject]@{
        scenario=$r.Scenario; version=$r.Version; run=$r.Run
        throughput_mb_s=[math]::Round($r.ThroughputMBps,3)
        avg_cpu_pct=[math]::Round($r.AvgCPU,2); peak_cpu_pct=[math]::Round($r.PeakCPU,2)
        peak_rss_mb=[math]::Round($r.PeakRSSMB,2)
        disconnects=$r.Disconnects; stalls=$r.Stalls; p95_read_ms=[math]::Round($r.P95ReadMs,3)
        streams=$r.Streams; viewers=$r.Viewers; slow_viewers=$r.SlowViewers
    }
}
foreach ($r in $medianRows) {
    $export += [pscustomobject]@{
        scenario=$r.Scenario; version=$r.Version; run=$r.Run
        throughput_mb_s=[math]::Round($r.ThroughputMBps,3)
        avg_cpu_pct=[math]::Round($r.AvgCPU,2); peak_cpu_pct=[math]::Round($r.PeakCPU,2)
        peak_rss_mb=[math]::Round($r.PeakRSSMB,2)
        disconnects=$r.Disconnects; stalls=$r.Stalls; p95_read_ms=[math]::Round($r.P95ReadMs,3)
        streams=$r.Streams; viewers=$r.Viewers; slow_viewers=$r.SlowViewers
    }
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$export | Export-Csv -Path (Join-Path $OutDir "results.csv") -NoTypeInformation -Encoding UTF8

$os = Get-CimInstance Win32_OperatingSystem
$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
$sb = [System.Text.StringBuilder]::new()
[void]$sb.AppendLine("# Результаты нагрузочных сценариев")
[void]$sb.AppendLine()
[void]$sb.AppendLine(("Машина: {0}; {1} логических CPU; {2:F1} ГБ RAM. ОС: {3}." -f $cpu.Name, $cpu.NumberOfLogicalProcessors, ($os.TotalVisibleMemorySize / 1MB), $os.Caption))
[void]$sb.AppendLine()
[void]$sb.AppendLine("Docker отсутствует: замер нативный. Публикаторы ffmpeg, нагрузочный клиент и оба сервера работают на одной машине. Каждый сценарий — 3 прогона по 60 с, в таблице медиана.")
[void]$sb.AppendLine()
[void]$sb.AppendLine("| Сценарий | Версия | Throughput, MB/s | Avg CPU, % | Peak CPU, % | Peak RSS, MB | Обрывы | Стопоры | p95 паузы, ms |")
[void]$sb.AppendLine("|---|---|---:|---:|---:|---:|---:|---:|---:|")
foreach ($r in ($medianRows | Sort-Object Scenario, @{Expression={ if ($_.Version -eq "Go") {0} else {1} }})) {
    [void]$sb.AppendLine(("| {0} | {1} | {2:F2} | {3:F1} | {4:F1} | {5:F1} | {6} | {7} | {8:F2} |" -f $r.Scenario, $r.Version, $r.ThroughputMBps, $r.AvgCPU, $r.PeakCPU, $r.PeakRSSMB, $r.Disconnects, $r.Stalls, $r.P95ReadMs))
}
[void]$sb.AppendLine()
[void]$sb.AppendLine("## Throughput по прогонам, MB/s")
[void]$sb.AppendLine()
[void]$sb.AppendLine("| Сценарий | Версия | run 1 | run 2 | run 3 |")
[void]$sb.AppendLine("|---|---|---:|---:|---:|")
foreach ($group in ($rows | Group-Object Scenario, Version | Sort-Object Name)) {
    $g = $group.Group | Sort-Object Run
    [void]$sb.AppendLine(("| {0} | {1} | {2:F2} | {3:F2} | {4:F2} |" -f $g[0].Scenario, $g[0].Version, $g[0].ThroughputMBps, $g[1].ThroughputMBps, $g[2].ThroughputMBps))
}
[void]$sb.AppendLine()
[void]$sb.AppendLine("## CPU по прогонам, %")
[void]$sb.AppendLine()
[void]$sb.AppendLine("| Сценарий | Версия | run 1 | run 2 | run 3 |")
[void]$sb.AppendLine("|---|---|---:|---:|---:|")
foreach ($group in ($rows | Group-Object Scenario, Version | Sort-Object Name)) {
    $g = $group.Group | Sort-Object Run
    [void]$sb.AppendLine(("| {0} | {1} | {2:F1} | {3:F1} | {4:F1} |" -f $g[0].Scenario, $g[0].Version, $g[0].AvgCPU, $g[1].AvgCPU, $g[2].AvgCPU))
}
[void]$sb.AppendLine()
[void]$sb.AppendLine('Методика: `throughput_mb_s` — суммарный HTTP-трафик FLV / фактическая длительность; CPU % — доля одного логического ядра по TotalProcessorTime процесса сервера (может быть >100%); RSS — WorkingSet64; паузы — время блокировки в Read, без первых 2 с прогрева и без искусственных sleep медленных зрителей.')
$sb.ToString() | Set-Content (Join-Path $OutDir "results.md") -Encoding UTF8
Write-Host "wrote $(Join-Path $OutDir 'results.csv')"
Write-Host "wrote $(Join-Path $OutDir 'results.md')"
