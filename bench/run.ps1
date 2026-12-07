param(
    [int]$Runs = 3,
    [int]$DurationSec = 60,
    [string]$OnlyVersion = "",
    [string]$OnlyScenario = ""
)

$ErrorActionPreference = "Stop"
[System.Threading.Thread]::CurrentThread.CurrentCulture = [System.Globalization.CultureInfo]::InvariantCulture

$Bench = $PSScriptRoot
$Root = Split-Path $PSScriptRoot -Parent
$Bin = Join-Path $Bench "bin"
$Results = Join-Path $Bench "results"
$Raw = Join-Path $Results "raw"
$Logs = Join-Path $Results "logs"
$Media = Join-Path $Bench "test.mp4"
$CsvPath = Join-Path $Results "results.csv"
$MdPath = Join-Path $Results "results.md"

New-Item -ItemType Directory -Force -Path $Bin, $Results, $Raw, $Logs | Out-Null
Get-ChildItem $Raw -File -ErrorAction SilentlyContinue | Remove-Item -Force
Get-ChildItem $Logs -File -ErrorAction SilentlyContinue | Remove-Item -Force

function Write-Step([string]$msg) {
    Write-Host ("[{0}] {1}" -f (Get-Date -Format "HH:mm:ss"), $msg)
}

function Get-Median([double[]]$values) {
    if ($values.Count -eq 0) { return 0 }
    $sorted = $values | Sort-Object
    $n = $sorted.Count
    if ($n % 2 -eq 1) { return [double]$sorted[[int](($n - 1) / 2)] }
    return ([double]$sorted[$n / 2 - 1] + [double]$sorted[$n / 2]) / 2
}

function Wait-Health([string]$url, [int]$timeoutSec = 20) {
    $deadline = (Get-Date).AddSeconds($timeoutSec)
    while ((Get-Date) -lt $deadline) {
        $code = & curl.exe -s -m 2 -o NUL -w "%{http_code}" $url
        if ($code -eq "200") { return }
        Start-Sleep -Milliseconds 300
    }
    throw "health check failed: $url"
}

function Wait-Live([string]$http, [string[]]$keys, [int]$timeoutSec = 25) {
    $deadline = (Get-Date).AddSeconds($timeoutSec)
    while ((Get-Date) -lt $deadline) {
        $all = $true
        foreach ($k in $keys) {
            $body = & curl.exe -s -m 2 "$http/status/$k"
            if ($body -notmatch '"status":"live"') { $all = $false; break }
        }
        if ($all) {
            Start-Sleep -Seconds 2
            return
        }
        Start-Sleep -Milliseconds 500
    }
    throw "streams did not become live in $timeoutSec s"
}

function Start-Publishers([int]$rtmpPort, [string[]]$keys) {
    $procs = @()
    foreach ($k in $keys) {
        $log = Join-Path $Logs ("ffmpeg-{0}.log" -f $k)
        $err = Join-Path $Logs ("ffmpeg-{0}.err" -f $k)
        $args = @(
            "-hide_banner", "-loglevel", "error", "-re", "-stream_loop", "-1",
            "-i", $Media, "-c", "copy", "-f", "flv",
            "rtmp://127.0.0.1:$rtmpPort/live/$k"
        )
        $procs += Start-Process -FilePath "ffmpeg" -ArgumentList $args -PassThru -WindowStyle Hidden `
            -RedirectStandardOutput $log -RedirectStandardError $err
    }
    return $procs
}

function Stop-Publishers($procs) {
    foreach ($p in $procs) {
        if ($p -and -not $p.HasExited) {
            Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
        }
    }
}

function Start-StreamServer([string]$exe, [int]$rtmpPort, [int]$httpPort, [string]$name) {
    $env:RTMP_ADDR = "127.0.0.1:$rtmpPort"
    $env:HTTP_ADDR = "127.0.0.1:$httpPort"
    $env:RTMP_READ_TIMEOUT = "5s"
    $env:GRACE_TIMEOUT = "30s"
    $env:LOG_LEVEL = "info"
    $env:RUST_LOG = "info"
    $log = Join-Path $Logs "$name.out.log"
    $err = Join-Path $Logs "$name.err.log"
    $p = Start-Process -FilePath $exe -PassThru -WindowStyle Hidden `
        -RedirectStandardOutput $log -RedirectStandardError $err
    Wait-Health "http://127.0.0.1:$httpPort/healthz"
    Write-Step "$name started (pid=$($p.Id), rtmp=$rtmpPort, http=$httpPort)"
    return $p
}

function Invoke-BenchRun($ver, $sc, [int]$run) {
    $tag = "{0}-{1}-r{2}" -f $ver.Name.ToLower(), $sc.Name.ToLower(), $run
    $keys = @()
    if ($sc.Streams -eq 1) {
        $keys = @($tag)
    } else {
        for ($i = 1; $i -le $sc.Streams; $i++) { $keys += "$tag-k$i" }
    }

    Write-Step ("{0} {1} run {2}/{3}: {4} stream(s), {5} viewers/stream, slow={6}" -f `
        $ver.Name, $sc.Name, $run, $Runs, $sc.Streams, $sc.Viewers, $sc.Slow)

    $publishers = @()
    $benchProc = $null
    try {
        $publishers = Start-Publishers $ver.RtmpPort $keys
        Wait-Live $ver.Http $keys

        $jsonPath = Join-Path $Raw ("{0}.json" -f $tag)
        $jsonErr = Join-Path $Raw ("{0}.bench.err" -f $tag)
        $args = @(
            "-http", $ver.Http,
            "-keys", ($keys -join ","),
            "-viewers", "$($sc.Viewers)",
            "-duration", "${DurationSec}s",
            "-slow", "$($sc.Slow)",
            "-slow-rate-kbps", "10",
            "-out", $jsonPath
        )
        $benchProc = Start-Process -FilePath (Join-Path $Bin "bench.exe") -ArgumentList $args `
            -PassThru -WindowStyle Hidden -RedirectStandardOutput (Join-Path $Raw "$tag.stdout") `
            -RedirectStandardError $jsonErr

        $proc = Get-Process -Id $ver.Pid
        $lastCpu = $proc.TotalProcessorTime.TotalSeconds
        $lastTime = Get-Date
        $samples = [System.Collections.Generic.List[object]]::new()

        while (-not $benchProc.HasExited) {
            Start-Sleep -Milliseconds 1000
            if ($benchProc.HasExited) { break }
            try {
                $proc.Refresh()
                $now = Get-Date
                $cpu = $proc.TotalProcessorTime.TotalSeconds
                $dt = ($now - $lastTime).TotalSeconds
                if ($dt -gt 0) {
                    $samples.Add([pscustomobject]@{
                        cpu_pct      = [double](($cpu - $lastCpu) / $dt * 100)
                        rss_mb       = [double]($proc.WorkingSet64 / 1MB)
                        timestamp_ms = [int64]((Get-Date) - $lastTime).TotalMilliseconds
                    })
                }
                $lastCpu = $cpu
                $lastTime = $now
            } catch { break }
        }

        $benchProc.WaitForExit()
        if (-not (Test-Path $jsonPath) -or (Get-Item $jsonPath).Length -eq 0) {
            throw "bench produced no output: $(Get-Content $jsonErr -Raw -ErrorAction SilentlyContinue)"
        }

        $b = Get-Content $jsonPath -Raw | ConvertFrom-Json
        $cpuValues = @($samples | ForEach-Object { $_.cpu_pct })
        $rssValues = @($samples | ForEach-Object { $_.rss_mb })
        $avgCpu = if ($cpuValues.Count) { ($cpuValues | Measure-Object -Average).Average } else { 0 }
        $peakCpu = if ($cpuValues.Count) { ($cpuValues | Measure-Object -Maximum).Maximum } else { 0 }
        $peakRss = if ($rssValues.Count) { ($rssValues | Measure-Object -Maximum).Maximum } else { 0 }

        $meta = [pscustomobject]@{
            scenario = $sc.Name
            version  = $ver.Name
            run      = $run
            keys     = $keys
            samples  = $samples
        }
        $meta | ConvertTo-Json -Depth 5 | Set-Content (Join-Path $Raw "$tag.meta.json") -Encoding UTF8

        return [pscustomobject]@{
            Scenario      = $sc.Name
            Version       = $ver.Name
            Run           = $run
            ThroughputMBps = [double]$b.throughput_mb_s
            AvgCPU        = [double]$avgCpu
            PeakCPU       = [double]$peakCpu
            PeakRSSMB     = [double]$peakRss
            Disconnects   = [int]$b.disconnects
            Stalls        = [int]$b.stalls
            P95ReadMs     = [double]$b.p95_read_ms
            ActualSeconds = [double]$b.actual_seconds
            TotalBytes    = [int64]$b.total_bytes
            Streams       = [int]$b.streams
            Viewers       = [int]$b.viewers
            SlowViewers   = [int]$b.slow_viewers
        }
    } finally {
        if ($benchProc -and -not $benchProc.HasExited) {
            Stop-Process -Id $benchProc.Id -Force -ErrorAction SilentlyContinue
        }
        Stop-Publishers $publishers
        Start-Sleep -Seconds 2
    }
}

# Build bench and servers.
Write-Step "building bench"
Push-Location $Bench
& go build -trimpath -o (Join-Path $Bin "bench.exe") .
$benchBuild = $LASTEXITCODE
Pop-Location
if ($benchBuild -ne 0) { throw "bench build failed" }

Write-Step "building Go server"
Push-Location (Join-Path $Root "go-realized")
& go build -trimpath -o (Join-Path $Bin "go-server.exe") ./cmd
$goBuild = $LASTEXITCODE
Pop-Location
if ($goBuild -ne 0) { throw "Go server build failed" }

Write-Step "building Rust server (release)"
$winlibs = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Directory -Filter "BrechtSanders.WinLibs.*" -ErrorAction SilentlyContinue | Select-Object -First 1
if ($winlibs -and (Test-Path (Join-Path $winlibs.FullName "mingw64\bin\dlltool.exe"))) {
    $env:PATH = "$(Join-Path $winlibs.FullName 'mingw64\bin');$env:PATH"
    Write-Step "using WinLibs binutils from $(Join-Path $winlibs.FullName 'mingw64\bin')"
} else {
    $gnuDlltool = Get-ChildItem "$env:USERPROFILE\.rustup\toolchains" -Recurse -Filter dlltool.exe -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($gnuDlltool) {
        $env:PATH = "$($gnuDlltool.DirectoryName);$env:PATH"
        Write-Step "using GNU binutils from $($gnuDlltool.DirectoryName)"
    }
}
Push-Location (Join-Path $Root "rust")
& cargo +stable-x86_64-pc-windows-gnu build --release
if ($LASTEXITCODE -ne 0) {
    Write-Step "GNU toolchain failed, trying default cargo"
    & cargo build --release
}
$rustBuild = $LASTEXITCODE
Pop-Location
if ($rustBuild -ne 0) { throw "Rust server build failed" }

$rustExe = Join-Path $Root "rust\target\release\streamtest.exe"
if (-not (Test-Path $rustExe)) { throw "missing $rustExe" }

if (-not (Test-Path $Media) -or (Get-Item $Media).Length -eq 0) {
    Write-Step "generating 30 s test.mp4"
    & ffmpeg -hide_banner -loglevel error -y `
        -f lavfi -i "testsrc=size=640x360:rate=30" `
        -f lavfi -i "sine=frequency=1000:sample_rate=48000" `
        -t 30 -c:v libx264 -preset veryfast -g 30 -keyint_min 30 -sc_threshold 0 `
        -pix_fmt yuv420p -c:a aac -b:a 128k -movflags +faststart $Media
    if ($LASTEXITCODE -ne 0) { throw "ffmpeg media generation failed" }
}

$versions = @(
    [pscustomobject]@{ Name = "Go"; Exe = (Join-Path $Bin "go-server.exe"); RtmpPort = 1935; Http = "http://127.0.0.1:8080"; Pid = 0 },
    [pscustomobject]@{ Name = "Rust"; Exe = $rustExe; RtmpPort = 1936; Http = "http://127.0.0.1:8081"; Pid = 0 }
)
if ($OnlyVersion) { $versions = @($versions | Where-Object { $_.Name -ieq $OnlyVersion }) }
if ($versions.Count -eq 0) { throw "unknown -OnlyVersion $OnlyVersion" }

$scenarios = @(
    [pscustomobject]@{ Name = "S1"; Streams = 1;  Viewers = 50;  Slow = 0 },
    [pscustomobject]@{ Name = "S2"; Streams = 1;  Viewers = 200; Slow = 0 },
    [pscustomobject]@{ Name = "S3"; Streams = 10; Viewers = 10;  Slow = 0 },
    [pscustomobject]@{ Name = "S4"; Streams = 1;  Viewers = 50;  Slow = 5 }
)
if ($OnlyScenario) { $scenarios = @($scenarios | Where-Object { $_.Name -ieq $OnlyScenario }) }
if ($scenarios.Count -eq 0) { throw "unknown -OnlyScenario $OnlyScenario" }

$servers = @()
$rows = @()
try {
    foreach ($ver in $versions) {
        $proc = Start-StreamServer $ver.Exe $ver.RtmpPort ([int]([uri]$ver.Http).Port) $ver.Name.ToLower()
        $ver.Pid = $proc.Id
        $servers += $proc
    }

    foreach ($ver in $versions) {
        foreach ($sc in $scenarios) {
            for ($r = 1; $r -le $Runs; $r++) {
                $rows += Invoke-BenchRun $ver $sc $r
                $last = $rows[-1]
                Write-Step ("  => {0:F2} MB/s, avgCPU {1:F1}%, peakRSS {2:F1} MB, disconnects {3}, stalls {4}, p95 {5:F2} ms" -f `
                    $last.ThroughputMBps, $last.AvgCPU, $last.PeakRSSMB, $last.Disconnects, $last.Stalls, $last.P95ReadMs)
                if ($r -lt $Runs) { Start-Sleep -Seconds 5 }
            }
        }
    }
} finally {
    foreach ($p in $servers) {
        if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    }
}

# Median rows.
$medianRows = @()
foreach ($group in ($rows | Group-Object Scenario, Version)) {
    $g = $group.Group
    $medianRows += [pscustomobject]@{
        Scenario      = $g[0].Scenario
        Version       = $g[0].Version
        Run           = "median"
        ThroughputMBps = [double](Get-Median @($g | ForEach-Object { $_.ThroughputMBps }))
        AvgCPU        = [double](Get-Median @($g | ForEach-Object { $_.AvgCPU }))
        PeakCPU       = [double](Get-Median @($g | ForEach-Object { $_.PeakCPU }))
        PeakRSSMB     = [double](Get-Median @($g | ForEach-Object { $_.PeakRSSMB }))
        Disconnects   = [int](Get-Median @($g | ForEach-Object { $_.Disconnects }))
        Stalls        = [int](Get-Median @($g | ForEach-Object { $_.Stalls }))
        P95ReadMs     = [double](Get-Median @($g | ForEach-Object { $_.P95ReadMs }))
        ActualSeconds = [double](Get-Median @($g | ForEach-Object { $_.ActualSeconds }))
        TotalBytes    = [int64](Get-Median @($g | ForEach-Object { $_.TotalBytes }))
        Streams       = [int]$g[0].Streams
        Viewers       = [int]$g[0].Viewers
        SlowViewers   = [int]$g[0].SlowViewers
    }
}

$export = @()
foreach ($r in $rows) {
    $export += [pscustomobject]@{
        scenario=$r.Scenario; version=$r.Version; run=$r.Run
        throughput_mb_s=[math]::Round($r.ThroughputMBps,3)
        avg_cpu_pct=[math]::Round($r.AvgCPU,2)
        peak_cpu_pct=[math]::Round($r.PeakCPU,2)
        peak_rss_mb=[math]::Round($r.PeakRSSMB,2)
        disconnects=$r.Disconnects; stalls=$r.Stalls
        p95_read_ms=[math]::Round($r.P95ReadMs,3)
        streams=$r.Streams; viewers=$r.Viewers; slow_viewers=$r.SlowViewers
    }
}
foreach ($r in $medianRows) {
    $export += [pscustomobject]@{
        scenario=$r.Scenario; version=$r.Version; run=$r.Run
        throughput_mb_s=[math]::Round($r.ThroughputMBps,3)
        avg_cpu_pct=[math]::Round($r.AvgCPU,2)
        peak_cpu_pct=[math]::Round($r.PeakCPU,2)
        peak_rss_mb=[math]::Round($r.PeakRSSMB,2)
        disconnects=$r.Disconnects; stalls=$r.Stalls
        p95_read_ms=[math]::Round($r.P95ReadMs,3)
        streams=$r.Streams; viewers=$r.Viewers; slow_viewers=$r.SlowViewers
    }
}
$export | Export-Csv -Path $CsvPath -NoTypeInformation -Encoding UTF8

$machine = [pscustomobject]@{
    os = (Get-CimInstance Win32_OperatingSystem).Caption
    cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name
    logical_cpus = (Get-CimInstance Win32_Processor | Select-Object -First 1).NumberOfLogicalProcessors
    ram_gb = [math]::Round((Get-CimInstance Win32_OperatingSystem).TotalVisibleMemorySize / 1MB, 1)
}

$sb = [System.Text.StringBuilder]::new()
[void]$sb.AppendLine("# Результаты нагрузочных сценариев")
[void]$sb.AppendLine()
[void]$sb.AppendLine(("Машина: {0}; {1} логических CPU; {2} ГБ RAM. ОС: {3}." -f `
    $machine.cpu, $machine.logical_cpus, $machine.ram_gb, $machine.os))
[void]$sb.AppendLine()
[void]$sb.AppendLine("Docker отсутствует: замер нативный. Публикаторы ffmpeg, нагрузочный клиент и оба сервера работают на одной машине. Каждый сценарий — 3 прогона по ${DurationSec} с, в таблице медиана.")
[void]$sb.AppendLine()
[void]$sb.AppendLine("| Сценарий | Версия | Throughput, MB/s | Avg CPU, % | Peak CPU, % | Peak RSS, MB | Обрывы | Стопоры | p95 паузы, ms |")
[void]$sb.AppendLine("|---|---|---:|---:|---:|---:|---:|---:|---:|")
foreach ($r in ($medianRows | Sort-Object Scenario, @{Expression={ if ($_.Version -eq "Go") {0} else {1} }})) {
    [void]$sb.AppendLine(("| {0} | {1} | {2:F2} | {3:F1} | {4:F1} | {5:F1} | {6} | {7} | {8:F2} |" -f `
        $r.Scenario, $r.Version, $r.ThroughputMBps, $r.AvgCPU, $r.PeakCPU, $r.PeakRSSMB, $r.Disconnects, $r.Stalls, $r.P95ReadMs))
}
[void]$sb.AppendLine()
[void]$sb.AppendLine("## Throughput по прогонам, MB/s")
[void]$sb.AppendLine()
[void]$sb.AppendLine("| Сценарий | Версия | run 1 | run 2 | run 3 |")
[void]$sb.AppendLine("|---|---|---:|---:|---:|")
foreach ($group in ($rows | Group-Object Scenario, Version | Sort-Object Name)) {
    $g = $group.Group | Sort-Object Run
    [void]$sb.AppendLine(("| {0} | {1} | {2:F2} | {3:F2} | {4:F2} |" -f `
        $g[0].Scenario, $g[0].Version, $g[0].ThroughputMBps, $g[1].ThroughputMBps, $g[2].ThroughputMBps))
}
[void]$sb.AppendLine()
[void]$sb.AppendLine('Методика: `throughput_mb_s` — суммарный HTTP-трафик FLV / фактическая длительность; CPU % — доля одного логического ядра по TotalProcessorTime процесса сервера (может быть >100%); RSS — WorkingSet64; паузы — время блокировки в Read, без первых 2 с прогрева и без искусственных sleep медленных зрителей.')
$sb.ToString() | Set-Content $MdPath -Encoding UTF8

Write-Step "done: $CsvPath"
Write-Step "done: $MdPath"
