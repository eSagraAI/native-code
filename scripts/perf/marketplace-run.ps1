<#
.SYNOPSIS
Profiles or photographs Marketplace on isolated data with a large catalog.

.DESCRIPTION
Launches the binary with its own NATIVE_CODE_DATA_DIR, user folder and project,
a cached remote catalog of 2500 apps and a folder of 300 discovered skills, so
your conversations, connectors and settings are never touched. The app opens
and closes Marketplace, scrolls, hovers, types in each search, changes category
and sort, opens and closes detail, switches tabs, resizes and idles.

  pwsh scripts/perf/marketplace-run.ps1 -Binary <native-code.exe> -Out marketplace.tsv
  pwsh scripts/perf/marketplace-run.ps1 -Binary <native-code.exe> -Mode tour -Out shots

Modes:
  perf  Writes one line per phase and prints the frame log (fps, draw, main CPU,
        views and by) and the process totals.
  tour  Saves PNGs for Apps/Skills/Templates and their detail in dark/light at
        1600 and 860 px. -Look filters with a comma list such as "light,860".
#>
param(
    [Parameter(Mandatory)][string]$Binary,
    [ValidateSet("perf", "tour")][string]$Mode = "perf",
    [Parameter(Mandatory)][string]$Out,
    [string]$Look = "",
    [string]$DataDir = "",
    [int]$CatalogApps = 2500,
    [int]$Skills = 300,
    [int]$TimeoutSeconds = 180,
    [switch]$KeepTemp
)
$ErrorActionPreference = "Stop"
$Binary = (Resolve-Path $Binary).Path
$ownTemp = -not $DataDir
$work = if ($ownTemp) {
    Join-Path ([IO.Path]::GetTempPath()) ("native-code-marketplace-" + [guid]::NewGuid().ToString("N"))
} else { $DataDir }
$data = Join-Path $work "data"
$project = Join-Path $work "project"
$user = Join-Path $work "user"
$tour = Join-Path $work "tour"
New-Item -ItemType Directory -Force $data, $project, $user, $tour | Out-Null

# Populated skill folder: discovery reads these from the isolated HOME.
foreach ($ix in 1..$Skills) {
    $skill = Join-Path $user (".claude/skills/sample-skill-{0:D4}" -f $ix)
    New-Item -ItemType Directory -Force $skill | Out-Null
    "---`nname: sample-skill-{0:D4}`ndescription: Reviews release area {0} and reports what changed, with owners and dates.`n---`n# Sample`n" -f $ix |
        Set-Content (Join-Path $skill "SKILL.md")
}

# Cached remote Composio catalog: 2500 extra searchable apps.
$connectors = Join-Path $data "connectors"
New-Item -ItemType Directory -Force $connectors | Out-Null
$categories = @("developer", "google", "communication", "productivity", "project", "design", "storage", "crm", "support", "finance", "other")
$sb = [System.Text.StringBuilder]::new(1MB)
$now = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
[void]$sb.Append("{`n  `"version`": 1,`n  `"fetchedAtMs`": $now,`n  `"apps`": [`n")
for ($ix = 0; $ix -lt $CatalogApps; $ix++) {
    $slug = "remote_toolkit_{0:D4}" -f $ix
    $name = "Remote Toolkit {0:D4}" -f $ix
    $category = $categories[$ix % $categories.Count]
    $desc = "Remote catalog entry {0} that integrates calendars, engineering repositories and support desks." -f $ix
    if ($ix -gt 0) { [void]$sb.Append(",`n") }
    [void]$sb.Append("    {`"slug`":`"$slug`",`"name`":`"$name`",`"description`":`"$desc`",`"category`":`"$category`",`"toolsCount`":$($ix % 60)}")
}
[void]$sb.Append("`n  ]`n}`n")
[IO.File]::WriteAllText((Join-Path $connectors "catalog-cache.json"), $sb.ToString())

$names = "NATIVE_CODE_DATA_DIR", "NATIVE_CODE_FRAME_LOG", "NATIVE_CODE_PERF_MARKETPLACE", "NATIVE_CODE_MARKETPLACE_TOUR", "NATIVE_CODE_MARKETPLACE_TOUR_LOOK", "USERPROFILE", "HOME"
$before = @{}
foreach ($name in $names) { $before[$name] = [Environment]::GetEnvironmentVariable($name) }
$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
$log = Join-Path $work "frames.log"
$result = Join-Path $work "marketplace.tsv"

if ($Mode -eq "tour") {
    Add-Type -ReferencedAssemblies System.Drawing.Common, System.Drawing.Primitives, System.Private.Windows.GdiPlus, System.Private.Windows.Core -TypeDefinition @'
using System; using System.Drawing; using System.Runtime.InteropServices;
public static class MarketplaceShot {
  [StructLayout(LayoutKind.Sequential)] struct Rect { public int L, T, R, B; }
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr w, out Rect r);
  [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr w, IntPtr dc, uint flags);
  [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
  delegate bool Visit(IntPtr w, IntPtr p);
  [DllImport("user32.dll")] static extern bool EnumWindows(Visit v, IntPtr p);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr w, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
  public static IntPtr Find(uint process) {
    var found = IntPtr.Zero; long largest = 0;
    EnumWindows((w, p) => {
      uint pid; GetWindowThreadProcessId(w, out pid);
      if (pid == process && IsWindowVisible(w)) {
        Rect r; GetWindowRect(w, out r); long area = (long)(r.R - r.L) * (r.B - r.T);
        if (area > largest) { largest = area; found = w; }
      }
      return true;
    }, IntPtr.Zero);
    return found;
  }
  public static void Save(IntPtr window, string path) {
    SetProcessDPIAware(); Rect r; GetWindowRect(window, out r);
    using (var image = new Bitmap(r.R - r.L, r.B - r.T))
    using (var g = Graphics.FromImage(image)) {
      var dc = g.GetHdc(); PrintWindow(window, dc, 2); g.ReleaseHdc(dc);
      image.Save(path, System.Drawing.Imaging.ImageFormat.Png);
    }
  }
}
'@
    New-Item -ItemType Directory -Force $Out | Out-Null
}

try {
    $env:NATIVE_CODE_DATA_DIR = $data
    $env:USERPROFILE = $user
    $env:HOME = $user
    if ($Mode -eq "perf") {
        $env:NATIVE_CODE_FRAME_LOG = $log
        $env:NATIVE_CODE_PERF_MARKETPLACE = $result
        $env:NATIVE_CODE_MARKETPLACE_TOUR = $null
        $env:NATIVE_CODE_MARKETPLACE_TOUR_LOOK = $null
    } else {
        $env:NATIVE_CODE_FRAME_LOG = $null
        $env:NATIVE_CODE_PERF_MARKETPLACE = $null
        $env:NATIVE_CODE_MARKETPLACE_TOUR = $tour
        $env:NATIVE_CODE_MARKETPLACE_TOUR_LOOK = $Look
    }
    $app = Start-Process -FilePath $Binary -ArgumentList "--dev-data", "--cwd", "`"$project`"" -PassThru
} finally {
    foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $before[$name]) }
}

$null = $app.Handle
$deadline = (Get-Date).AddSeconds($TimeoutSeconds)
$peak = 0
$cpuBefore = $null
$windowCpu = $null
while (-not $app.HasExited -and (Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 60
    $app.Refresh()
    if (-not $app.HasExited) { $peak = [Math]::Max($peak, $app.WorkingSet64) }
    foreach ($ready in Get-ChildItem $tour -Filter *.ready -ErrorAction SilentlyContinue) {
        [MarketplaceShot]::Save([MarketplaceShot]::Find($app.Id), (Join-Path $Out ($ready.BaseName + ".png")))
        Remove-Item $ready.FullName
    }
}
$finished = $app.HasExited
$cpu = $null
if ($finished) {
    try { $cpu = $app.TotalProcessorTime.TotalSeconds } catch { }
} else {
    Stop-Process -Id $app.Id -Force
    $app.WaitForExit()
}
if ($Mode -eq "perf") {
    if (-not (Test-Path $result)) { throw "The app wrote no profile (exit code $($app.ExitCode))" }
    Write-Output ("PROCESS: peak={0:N0}MB cpu={1:N2}s" -f ($peak / 1MB), $cpu)
    Write-Output "--- PHASES ---"
    Get-Content $result
    if (Test-Path $log) {
        $lines = @(Get-Content $log | Where-Object { $_ -match "\sfps=" })
        Write-Output "--- FRAME LOG ---"
        $lines
        $n = 0; $fps = 0.0; $draw = 0.0; $worst = 0.0; $busy = 0.0; $main = 0.0
        foreach ($line in $lines) {
            if ($line -match "fps=(\d+)\s+layout=(\d+)\s+paint=(\d+)\s+refresh=(\d+)\s+draw=([\d.]+)/([\d.]+)ms\s+busy=([\d.]+)%\s+main=([\d.]+)%") {
                $n++
                $fps += [double]$Matches[1]
                $draw += [double]$Matches[5]
                $worst = [Math]::Max($worst, [double]$Matches[6])
                $busy += [double]$Matches[7]
                $main += [double]$Matches[8]
            }
        }
        if ($n -gt 0) {
            Write-Output ""
            Write-Output ("AVERAGE over {0}s: fps={1:N1} draw={2:N2}ms worst={3:N2}ms busy={4:N1}% main={5:N1}%" -f `
                $n, ($fps / $n), ($draw / $n), $worst, ($busy / $n), ($main / $n))
        }
    } else {
        Write-Output "No frame log at $log"
    }
    @(Get-Content $result) + ("process`tpeak={0:N0}MB`tcpu={1:N2}s" -f ($peak / 1MB), $cpu) | Set-Content $Out
}
if ($ownTemp) {
    if ($KeepTemp) { Write-Output "Temp kept at $work" }
    else { Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue }
} else {
    Write-Output "Data dir: $work"
}
if (-not $finished) { throw "The app did not finish in $TimeoutSeconds s" }
