# Builds Native Code Host for Windows x64 and packs it as
# native-code-host-windows-x64.zip plus its SHA-256.
#
#   powershell -ExecutionPolicy Bypass -File scripts/package-host-windows.ps1 [--out DIR]
#
# Runs on Windows x64 with Rust MSVC. Uses the same release profile as
# scripts/package-host.sh (strip symbols, no LTO, 16 codegen units), checks that
# the binary reports the workspace version, and writes the zip containing
# native-code-host.exe, LICENSE, NOTICE and docs/licenses/LICENSE-CUA-DRIVER-MIT.
# Default output folder: dist/host.

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$out = "dist/host"
for ($i = 0; $i -lt $args.Count; $i++) {
  switch ($args[$i]) {
    "--out" {
      if ($i + 1 -ge $args.Count) { throw "--out needs a folder" }
      $out = $args[++$i]
    }
    "-Out" {
      if ($i + 1 -ge $args.Count) { throw "-Out needs a folder" }
      $out = $args[++$i]
    }
    default { throw "Unknown option: $($args[$i])" }
  }
}

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$arch = if ($env:PROCESSOR_ARCHITECTURE -eq "AMD64" -or $env:PROCESSOR_ARCHITEW6432 -eq "AMD64") {
  "x64"
} else {
  $null
}
if (-not $arch) {
  throw "Native Code Host Windows package is built on Windows x64."
}

$manifest = "crates/native-code-gpui/Cargo.toml"
$match = Select-String -Path $manifest -Pattern '^version = "([^"]+)"' | Select-Object -First 1
if (-not $match) { throw "Cannot read the workspace version from $manifest" }
$version = $match.Matches[0].Groups[1].Value

$env:CARGO_PROFILE_RELEASE_STRIP = "symbols"
$env:CARGO_PROFILE_RELEASE_LTO = "false"
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = "16"
& cargo build --locked --release --manifest-path $manifest -p native-code-host
if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }

$targetRoot = if ($env:CARGO_TARGET_DIR) {
  [System.IO.Path]::GetFullPath($env:CARGO_TARGET_DIR)
} else {
  Join-Path $root "crates/native-code-gpui/target"
}
$built = Join-Path $targetRoot "release/native-code-host.exe"
if (-not (Test-Path -LiteralPath $built)) { throw "Missing built binary: $built" }

$found = (& $built --version).Trim()
if ($found -ne $version) { throw "Expected $version, built $found" }

$files = @("LICENSE", "NOTICE", "docs/licenses/LICENSE-CUA-DRIVER-MIT")
foreach ($file in $files) {
  if (-not (Test-Path -LiteralPath (Join-Path $root $file))) { throw "Missing $file" }
}

$stage = Join-Path ([System.IO.Path]::GetTempPath()) ("nc-host-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $stage | Out-Null
try {
  Copy-Item -LiteralPath $built -Destination (Join-Path $stage "native-code-host.exe")
  foreach ($file in $files) {
    $destination = Join-Path $stage $file
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $destination) | Out-Null
    Copy-Item -LiteralPath (Join-Path $root $file) -Destination $destination
  }

  New-Item -ItemType Directory -Force -Path $out | Out-Null
  $name = "native-code-host-windows-x64.zip"
  $zipPath = Join-Path (Resolve-Path $out).Path $name
  if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }

  Add-Type -AssemblyName System.IO.Compression
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $archive = [System.IO.Compression.ZipFile]::Open($zipPath, [System.IO.Compression.ZipArchiveMode]::Create)
  try {
    $entries = @("native-code-host.exe") + $files
    foreach ($entry in $entries) {
      [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
        $archive,
        (Join-Path $stage $entry),
        $entry,
        [System.IO.Compression.CompressionLevel]::Optimal
      )
    }
  } finally {
    $archive.Dispose()
  }

  $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zipPath).Hash.ToLowerInvariant()
  $line = "$hash  $name`n"
  [System.IO.File]::WriteAllText(
    "$zipPath.sha256",
    $line,
    (New-Object System.Text.UTF8Encoding($false))
  )
  Write-Output $line.TrimEnd()
} finally {
  if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
}
