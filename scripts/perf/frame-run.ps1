<#
.SYNOPSIS
Measures frames, draw time, main-thread CPU and working set of a replayed reply,
a finished reply scrolling, or the 10,000-message fixture, hands-off, on Windows.

.DESCRIPTION
Same purpose as frame-run.sh, adapted for Windows. It creates an isolated
NATIVE_CODE_DATA_DIR, replaces Claude with fake-claude-stream.py through a
compiled launcher, truncates the frame log once the measured window starts and
prints the per-second lines plus averages.

  powershell -ExecutionPolicy Bypass -File scripts/perf/frame-run.ps1 `
    -Binary crates/native-code-gpui/target/release/native-code.exe -Mode stream -Seconds 12

Modes:
  stream   Replays a Markdown reply at 25Hz and measures while it streams.
  scroll   Streams a reply, lets it finish, then scrolls it with
           NATIVE_CODE_PERF_SCROLL for the measured window.
  fixture  Opens the 10,000-row Scroll lab fixture while perf-scrolling it.
  idle     Launches an empty profile and measures the idle window.
  startup  Waits for the first presented frame and reports its timestamp.

Use -DataDir to reuse a prepared profile across runs (warm startup).
#>
param(
    [string]$Binary = "",
    [ValidateSet("stream", "scroll", "fixture", "idle", "startup")]
    [string]$Mode = "stream",
    [int]$Seconds = 12,
    [int]$Warmup = 3,
    [double]$ScrollSpeed = 1500,
    [string]$DataDir = "",
    [switch]$KeepTemp
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
if (-not $Binary) {
    $release = Join-Path $root "crates/native-code-gpui/target/release/native-code.exe"
    $dev = Join-Path $root "crates/native-code-gpui/target/native-dev/native-code.exe"
    if (Test-Path $release) { $Binary = $release } else { $Binary = $dev }
}
if (-not (Test-Path $Binary)) { throw "No native binary at $Binary" }
$Binary = (Resolve-Path $Binary).Path

$ownTemp = -not $DataDir
if ($ownTemp) {
    $work = Join-Path ([IO.Path]::GetTempPath()) ("native-code-perf-" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Force -Path $work | Out-Null
} else {
    $work = (Resolve-Path (New-Item -ItemType Directory -Force -Path $DataDir)).Path
}
$data = Join-Path $work "data"
$project = Join-Path $work "project"
New-Item -ItemType Directory -Force -Path $data, $project | Out-Null
$log = Join-Path $work "frames.log"
$appLog = Join-Path $data "logs/native-code.log"

function Reset-Environment {
    foreach ($name in @(
        "NATIVE_CODE_DATA_DIR", "NATIVE_CODE_FRAME_LOG", "NATIVE_CODE_PERF_PROMPT",
        "NATIVE_CODE_PERF_SCROLL", "NATIVE_CODE_CLAUDE_BINARY", "REPLAY_SECONDS",
        "REPLAY_INTERVAL_MS", "REPLAY_CHARS", "REPLAY_MARK"
    )) {
        Remove-Item "Env:$name" -ErrorAction SilentlyContinue
    }
}

function Build-Replay {
    $replayDir = Join-Path $work "replay"
    New-Item -ItemType Directory -Force -Path $replayDir | Out-Null
    $exe = Join-Path $replayDir "fake-claude.exe"
    if (-not (Test-Path $exe)) {
        $source = Join-Path $PSScriptRoot "fake-claude-stream.rs"
        & rustc -O $source -o $exe
        if ($LASTEXITCODE -ne 0) { throw "rustc could not build the replay launcher" }
        Copy-Item (Join-Path $PSScriptRoot "fake-claude-stream.py") (Join-Path $replayDir "fake-claude-stream.py")
    }
    return $exe
}

function Start-App([string[]]$AppArgs) {
    if (Test-Path $log) { Remove-Item $log -Force }
    $p = Start-Process -FilePath $Binary -ArgumentList $AppArgs -PassThru
    return $p
}

function Wait-Mark([int]$LimitSeconds = 60) {
    $mark = Join-Path $work "streaming"
    for ($i = 0; $i -lt $LimitSeconds; $i++) {
        if (Test-Path $mark) { return }
        Start-Sleep -Seconds 1
    }
    throw "No reply streamed in $LimitSeconds s"
}

function Report-Averages {
    if (-not (Test-Path $log)) { return }
    $lines = @(Get-Content $log | Where-Object { $_ -match "\sfps=" })
    $n = 0; $fps = 0.0; $layout = 0.0; $paint = 0.0; $busy = 0.0; $draw = 0.0
    foreach ($line in $lines) {
        if ($line -match "fps=(\d+)\s+layout=(\d+)\s+paint=(\d+)\s+refresh=(\d+)\s+draw=([\d.]+)/([\d.]+)ms\s+busy=([\d.]+)%") {
            $n++
            $fps += [double]$Matches[1]
            $layout += [double]$Matches[2]
            $paint += [double]$Matches[3]
            $busy += [double]$Matches[7]
            $draw += [double]$Matches[5]
        }
    }
    if ($n -gt 0) {
        Write-Output ""
        Write-Output ("AVERAGE over {0}s: fps={1:N0} layout={2:N0} paint={3:N0} draw={4:N2}ms busy={5:N1}%" -f `
            $n, ($fps / $n), ($layout / $n), ($paint / $n), ($draw / $n), ($busy / $n))
    }
}

function Cpu-Seconds($p) {
    try {
        $proc = Get-Process -Id $p.Id -ErrorAction Stop
        return $proc.TotalProcessorTime.TotalSeconds
    } catch {
        return 0
    }
}

function Finish-App($p) {
    if (-not $p) { return }
    Start-Sleep -Milliseconds 250
    try {
        $proc = Get-Process -Id $p.Id -ErrorAction Stop
        $proc.Refresh()
        Write-Output ("PROCESS: rss={0:N1}MB private={1:N1}MB cpu={2:N2}s" -f `
            ($proc.WorkingSet64 / 1MB), ($proc.PrivateMemorySize64 / 1MB), $proc.TotalProcessorTime.TotalSeconds)
    } catch {
        Write-Output "PROCESS: exited before sampling"
    }
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Milliseconds 300
}

function Truncate-Log {
    if (Test-Path $log) { [IO.File]::WriteAllText($log, "") }
}

Reset-Environment
$env:NATIVE_CODE_DATA_DIR = $data
$env:NATIVE_CODE_FRAME_LOG = $log
if (Test-Path $appLog) { Remove-Item $appLog -Force }

$p = $null
$windowCpu = $null
try {
    switch ($Mode) {
        "stream" {
            $env:NATIVE_CODE_CLAUDE_BINARY = Build-Replay
            $env:NATIVE_CODE_PERF_PROMPT = "stream"
            $env:REPLAY_SECONDS = [string]($Seconds + $Warmup + 20)
            $env:REPLAY_MARK = (Join-Path $work "streaming")
            $p = Start-App @("--dev-data", "--cwd", $project)
            Wait-Mark
            Start-Sleep -Seconds $Warmup
            Truncate-Log
            $cpuBefore = Cpu-Seconds $p
            Start-Sleep -Seconds $Seconds
            $windowCpu = (Cpu-Seconds $p) - $cpuBefore
            Finish-App $p
        }
        "scroll" {
            $env:NATIVE_CODE_CLAUDE_BINARY = Build-Replay
            $env:NATIVE_CODE_PERF_PROMPT = "stream"
            $env:NATIVE_CODE_PERF_SCROLL = [string]$ScrollSpeed
            $replySeconds = $Seconds + 35
            $env:REPLAY_SECONDS = [string]$replySeconds
            $env:REPLAY_MARK = (Join-Path $work "streaming")
            $p = Start-App @("--dev-data", "--cwd", $project)
            Wait-Mark
            Start-Sleep -Seconds ($replySeconds + 4)
            Truncate-Log
            Start-Sleep -Seconds $Seconds
            Finish-App $p
        }
        "fixture" {
            $env:NATIVE_CODE_PERF_SCROLL = [string]$ScrollSpeed
            $p = Start-App @("--dev-data", "--fixture", "--cwd", $project)
            Start-Sleep -Seconds $Warmup
            Truncate-Log
            $cpuBefore = Cpu-Seconds $p
            Start-Sleep -Seconds $Seconds
            $windowCpu = (Cpu-Seconds $p) - $cpuBefore
            Finish-App $p
        }
        "idle" {
            $p = Start-App @("--dev-data", "--cwd", $project)
            Start-Sleep -Seconds $Warmup
            Truncate-Log
            $cpuBefore = Cpu-Seconds $p
            Start-Sleep -Seconds $Seconds
            $windowCpu = (Cpu-Seconds $p) - $cpuBefore
            Finish-App $p
        }
        "startup" {
            $p = Start-App @("--dev-data", "--cwd", $project)
            Start-Sleep -Seconds $Seconds
            Finish-App $p
        }
    }
} finally {
    if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    Reset-Environment
}

if ($null -ne $windowCpu) {
    Write-Output ("WINDOW_CPU: {0:N2}s ({1:N1}% of one core over {2}s)" -f $windowCpu, (100 * $windowCpu / [Math]::Max(1, $Seconds)), $Seconds)
}
if (Test-Path $log) { Get-Content $log }
if (Test-Path $appLog) {
    Write-Output "APP LOG:"
    Get-Content $appLog | Where-Object { $_ -match "starting|Workspace ready|First frame|ERROR" } | Select-Object -First 12
}
Report-Averages
Write-Output "Log: $log"
if ($ownTemp) {
    if ($KeepTemp) { Write-Output "Temp kept at $work" }
    else { Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue }
} else {
    Write-Output "Data dir: $work"
}
