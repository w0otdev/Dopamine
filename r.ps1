param(
    [switch]$Release
)

$ErrorActionPreference = 'Stop'
$profile = if ($Release) { 'release' } else { 'debug' }
$targetDir = Join-Path $PSScriptRoot "target\$profile"

# 1. Stop any running instance from the previous session and wait for file unlock
$running = Get-Process -Name 'dopamine' -ErrorAction SilentlyContinue
if ($running) {
    $running | Stop-Process -Force -ErrorAction SilentlyContinue
    $deadline = (Get-Date).AddSeconds(2)
    while ((Get-Process -Name 'dopamine' -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 50
    }
}

# 2. Clean previous session binary/PDB/build junk for this crate while keeping dependency & incremental caches
if (Test-Path $targetDir) {
    Remove-Item -Force -ErrorAction SilentlyContinue `
        (Join-Path $targetDir 'dopamine.exe'), `
        (Join-Path $targetDir 'dopamine.pdb'), `
        (Join-Path $targetDir 'dopamine.d')
    $selfBuildDir = Join-Path $targetDir 'build\dopamine'
    if (Test-Path $selfBuildDir) {
        Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $selfBuildDir
    }
    $depsDir = Join-Path $targetDir 'deps'
    if (Test-Path $depsDir) {
        Get-ChildItem -Path $depsDir -Filter 'dopamine-*' -ErrorAction SilentlyContinue |
            Remove-Item -Force -ErrorAction SilentlyContinue
    }
}

# 3. Allow sccache + incremental compilation to work together for fast cached rebuilds
if (-not $Release) {
    $env:CARGO_INCREMENTAL = '1'
}
$env:SCCACHE_ALLOW_INCREMENTAL = 'cache'

# 4. Build (reusing cached dependencies + sccache + incremental cache)
Push-Location $PSScriptRoot
try {
    if ($Release) {
        cargo build --release
    } else {
        cargo build
    }
    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }
} finally {
    Pop-Location
}

# 5. Launch the freshly built app
$exe = Join-Path $targetDir 'dopamine.exe'
Start-Process -FilePath $exe -WorkingDirectory $PSScriptRoot | Out-Null
Write-Host "Started $exe ($profile)"
