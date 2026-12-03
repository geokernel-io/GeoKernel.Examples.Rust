param([switch]$Release)
# Runs the example with the published GeoKernel SDK 1.5.41; AcquireSdk.ps1 downloads it and checks
# its SHA-256 on first use. Set GEOKERNEL_BIN to use another native runtime.
$ErrorActionPreference = 'Stop'
$cargoCommand = Get-Command cargo -ErrorAction SilentlyContinue
$cargoPath = if ($cargoCommand) { $cargoCommand.Source } else { Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe' }
if (!(Test-Path -LiteralPath $cargoPath)) { throw 'Rust cargo is not installed or could not be located' }
if (-not $env:GEOKERNEL_BIN) {
    & (Join-Path $PSScriptRoot 'AcquireSdk.ps1')
    $env:GEOKERNEL_BIN = (Resolve-Path (Join-Path $PSScriptRoot '../packages/GeoKernel/1.5.41/windows-x64')).Path
}
$arguments = @('run', '--locked', '--manifest-path', (Join-Path $PSScriptRoot 'Cargo.toml'))
if ($args.Count) { $runArguments = @("--") + $args } else { $runArguments = @() }
if ($Release) { $arguments += '--release' }
$arguments += $runArguments  # e.g. .\run.ps1 -Release --smoke
if (-not $env:QT_PLUGIN_PATH) {
    $plugins = Join-Path $env:GEOKERNEL_BIN 'plugins'
    $env:QT_PLUGIN_PATH = if (Test-Path -LiteralPath (Join-Path $plugins 'platforms/qwindows.dll')) { $plugins } else { $env:GEOKERNEL_BIN }
}
$env:Path = "$env:GEOKERNEL_BIN;$env:Path"
& $cargoPath @arguments
if ($LASTEXITCODE -ne 0) { throw "TextPromptChangeDetection failed: $LASTEXITCODE" }
