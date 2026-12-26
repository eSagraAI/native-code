<#
.SYNOPSIS
Profiles Settings, or photographs every Settings page, on isolated data.

.DESCRIPTION
Launches the binary with its own NATIVE_CODE_DATA_DIR and user folder and a
400-thread fixture, so neither your conversations nor your accounts are read.

  pwsh scripts/perf/settings-run.ps1 -Binary <native-code.exe> -Out settings.tsv
  pwsh scripts/perf/settings-run.ps1 -Binary <native-code.exe> -Mode tour -Out shots

Modes:
  perf  Opens, navigates, hovers, scrolls, types, drags a slider, resizes and
        idles; -Out receives one line per phase and the process totals.
  tour  Saves one PNG per page and screen in the -Out folder.
#>
param(
    [Parameter(Mandatory)][string]$Binary,
    [ValidateSet("perf", "tour")][string]$Mode = "perf",
    [Parameter(Mandatory)][string]$Out,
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

Add-Type -ReferencedAssemblies System.Drawing.Common, System.Drawing.Primitives, System.Private.Windows.GdiPlus, System.Private.Windows.Core -TypeDefinition @'
using System; using System.Drawing; using System.Runtime.InteropServices;
public static class SettingsShot {
  [StructLayout(LayoutKind.Sequential)] struct Rect { public int L, T, R, B; }
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr w, out Rect r);
  [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr w, IntPtr dc, uint flags);
  [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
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

$names = "NATIVE_CODE_DATA_DIR", "NATIVE_CODE_PERF_SETTINGS", "NATIVE_CODE_SETTINGS_TOUR", "USERPROFILE", "HOME"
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
        [SettingsShot]::Save($app.MainWindowHandle, (Join-Path $Out ($ready.BaseName + ".png")))
        Remove-Item $ready.FullName
    }
}
$finished = $app.HasExited
if (-not $finished) { Stop-Process -Id $app.Id -Force; $app.WaitForExit() }
if ($Mode -eq "perf") {
    if (-not (Test-Path $result)) { throw "The app wrote no profile" }
    $total = "process`tcpu={0:N2}s`tpeak={1:N0}MB" -f $app.TotalProcessorTime.TotalSeconds, ($peak / 1MB)
    @(Get-Content $result) + $total | Set-Content $Out
    Get-Content $Out
}
if ($ownTemp) { Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue }
if (-not $finished) { throw "The app did not finish in $TimeoutSeconds s" }
