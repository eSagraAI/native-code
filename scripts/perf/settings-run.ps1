<#
.SYNOPSIS
Profiles Settings, or photographs every Settings page, on isolated data.

.DESCRIPTION
Launches the binary with its own NATIVE_CODE_DATA_DIR and user folder and a
400-thread fixture, so your conversations and settings are never touched.
Pages that ask this computer (network, Docker, installed CLIs) still show its
answers: look at the pictures before sharing them.

  pwsh scripts/perf/settings-run.ps1 -Binary <native-code.exe> -Out settings.tsv
  pwsh scripts/perf/settings-run.ps1 -Binary <native-code.exe> -Mode tour -Out shots

Modes:
  perf  Opens, navigates, hovers, scrolls, types, drags a slider, resizes and
        idles; -Out receives one line per phase and the process totals.
  tour  Saves one PNG per page and screen in the -Out folder; -Pages limits it
        to a comma-separated list such as "general,mcp" and -Look changes how
        they are taken: any of open (every section expanded), narrow, wide and
        light, separated by commas.
#>
param(
    [Parameter(Mandatory)][string]$Binary,
    [ValidateSet("perf", "tour")][string]$Mode = "perf",
    [Parameter(Mandatory)][string]$Out,
    [string]$Pages = "",
    [string]$Look = "",
    [string]$DataDir = "",
    [int]$TimeoutSeconds = 180
)
$ErrorActionPreference = "Stop"
$Binary = (Resolve-Path $Binary).Path
$ownTemp = -not $DataDir
$work = if ($ownTemp) {
    Join-Path ([IO.Path]::GetTempPath()) ("native-code-settings-" + [guid]::NewGuid().ToString("N"))
} else { $DataDir }
$data = Join-Path $work "data"
$project = Join-Path $work "project"
$user = Join-Path $work "user"
$tour = Join-Path $work "tour"
New-Item -ItemType Directory -Force $data, $project, $user, $tour | Out-Null
# A lived-in profile: a personal skill collection and long project instructions.
foreach ($ix in 1..120) {
    $skill = Join-Path $user (".claude/skills/sample-skill-{0:D3}" -f $ix)
    New-Item -ItemType Directory -Force $skill | Out-Null
    "---`nname: sample-skill-{0:D3}`ndescription: Reviews release area {0} and reports what changed, with owners and dates.`n---`n# Sample`n" -f $ix |
        Set-Content (Join-Path $skill "SKILL.md")
}
"# Guide`n" + ("Keep changes small, tested and documented.`n" * 700) | Set-Content (Join-Path $project "AGENTS.md")

Add-Type -ReferencedAssemblies System.Drawing.Common, System.Drawing.Primitives, System.Private.Windows.GdiPlus, System.Private.Windows.Core -TypeDefinition @'
using System; using System.Drawing; using System.Runtime.InteropServices;
public static class SettingsShot {
  [StructLayout(LayoutKind.Sequential)] struct Rect { public int L, T, R, B; }
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr w, out Rect r);
  [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr w, IntPtr dc, uint flags);
  [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
  delegate bool Visit(IntPtr w, IntPtr p);
  [DllImport("user32.dll")] static extern bool EnumWindows(Visit v, IntPtr p);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr w, out uint pid);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
  // The app's largest visible window; GPUI windows are not a "main window".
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

$names = "NATIVE_CODE_DATA_DIR", "NATIVE_CODE_PERF_SETTINGS", "NATIVE_CODE_SETTINGS_TOUR", "NATIVE_CODE_SETTINGS_PAGES", "NATIVE_CODE_SETTINGS_LOOK", "USERPROFILE", "HOME"
$before = @{}
foreach ($name in $names) { $before[$name] = [Environment]::GetEnvironmentVariable($name) }
$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
$result = Join-Path $work "settings.tsv"
try {
    $env:NATIVE_CODE_DATA_DIR = $data
    $env:USERPROFILE = $user
    $env:HOME = $user
    if ($Mode -eq "perf") {
        $env:NATIVE_CODE_PERF_SETTINGS = $result
        $env:NATIVE_CODE_SETTINGS_TOUR = $null
    } else {
        $env:NATIVE_CODE_PERF_SETTINGS = $null
        $env:NATIVE_CODE_SETTINGS_TOUR = $tour
        $env:NATIVE_CODE_SETTINGS_PAGES = $Pages
        $env:NATIVE_CODE_SETTINGS_LOOK = $Look
        New-Item -ItemType Directory -Force $Out | Out-Null
    }
    $app = Start-Process -FilePath $Binary -ArgumentList "--dev-data", "--cwd", "`"$project`"" -PassThru
} finally {
    foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $before[$name]) }
}
$null = $app.Handle
$deadline = (Get-Date).AddSeconds($TimeoutSeconds)
$peak = 0
while (-not $app.HasExited -and (Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 60
    $app.Refresh()
    if (-not $app.HasExited) { $peak = [Math]::Max($peak, $app.WorkingSet64) }
    foreach ($ready in Get-ChildItem $tour -Filter *.ready -ErrorAction SilentlyContinue) {
        [SettingsShot]::Save([SettingsShot]::Find($app.Id), (Join-Path $Out ($ready.BaseName + ".png")))
        Remove-Item $ready.FullName
    }
}
$finished = $app.HasExited
if (-not $finished) { Stop-Process -Id $app.Id -Force; $app.WaitForExit() }
if ($Mode -eq "perf") {
    if (-not (Test-Path $result)) { throw "The app wrote no profile (exit code $($app.ExitCode))" }
    $total = "process`tcpu={0:N2}s`tpeak={1:N0}MB" -f $app.TotalProcessorTime.TotalSeconds, ($peak / 1MB)
    @(Get-Content $result) + $total | Set-Content $Out
    Get-Content $Out
}
if ($ownTemp) { Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue }
if (-not $finished) { throw "The app did not finish in $TimeoutSeconds s" }
