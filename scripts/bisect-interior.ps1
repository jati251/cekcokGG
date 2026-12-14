[CmdletBinding()]
param(
    [string]$Case = ""
)

$ErrorActionPreference = 'Stop'

$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$cfgCandidates = @(
    (Join-Path $env:APPDATA 'app.cekcokgg.launcher\launcher-config.json'),
    (Join-Path $env:LOCALAPPDATA 'cekcokgg\launcher-config.json')
)
$cfgPath = $cfgCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if (-not $cfgPath) {
    throw "launcher-config.json not found in: $($cfgCandidates -join ', ')"
}

$cfg = Get-Content -LiteralPath $cfgPath -Raw | ConvertFrom-Json
$larpExe = Join-Path $repo 'target\release\cekcokgg.exe'
if (-not (Test-Path -LiteralPath $larpExe)) {
    throw "Project binary not found: $larpExe (build release dulu)"
}
$gameDir = $cfg.paths.gameDir
$dataDir = $cfg.paths.dataDir
$cacheDir = $cfg.paths.cacheDir
$console = if ($cfg.launch.console) { $cfg.launch.console } else { 'xbox-s' }
$gameExe = Join-Path $gameDir 'game_scarlett_master.exe'

if (-not (Test-Path -LiteralPath $gameExe)) { throw "game_scarlett_master.exe not found: $gameExe" }

$tests = [ordered]@{
    "0"  = @{ Name = "Baseline (no bisect overrides)"; Env = @{} }
    "1"  = @{ Name = "Disable ALL DXIL opts (LARP_SHADER_OPT=0)"; Env = @{ LARP_SHADER_OPT = "0" } }
    "1a" = @{ Name = "Disable DXIL FAST_FP only (LARP_SHADER_OPT=15871)"; Env = @{ LARP_SHADER_OPT = "15871" } }
    "1b" = @{ Name = "Disable DXIL WIDE only (LARP_SHADER_OPT=12287)"; Env = @{ LARP_SHADER_OPT = "12287" } }
    "1c" = @{ Name = "Disable DXIL REUSE/LICM only (LARP_SHADER_OPT=16319)"; Env = @{ LARP_SHADER_OPT = "16319" } }
    "2"  = @{ Name = "Disable Barrier Merge (LARP_BARRIER_MERGE=0)"; Env = @{ LARP_BARRIER_MERGE = "0" } }
    "3"  = @{ Name = "Disable Zero-GS Tiled Lighting (LARP_ZERO_GS=0)"; Env = @{ LARP_ZERO_GS = "0" } }
    "4"  = @{ Name = "Disable RT Behind/Tiny-Prop Cull (LARP_RT_BEHIND_CULL=0)"; Env = @{ LARP_RT_BEHIND_CULL = "0" } }
    "5"  = @{ Name = "Disable Slab PREFER_FAST_TRACE (LARP_RT_FAST_TRACE=0)"; Env = @{ LARP_RT_FAST_TRACE = "0" } }
    "6"  = @{ Name = "Disable Single-Queue (LARP_ONE_QUEUE=0)"; Env = @{ LARP_ONE_QUEUE = "0" } }
}

if (-not $Case) {
    Write-Host "`n=== Interior Flicker Bisect Runner (console: $console) ===" -ForegroundColor Cyan
    foreach ($k in $tests.Keys) {
        Write-Host ("  [{0,-2}] {1}" -f $k, $tests[$k].Name)
    }
    $Case = (Read-Host "`nPilih nomor test").Trim().ToLowerInvariant()
} else {
    $Case = $Case.Trim().ToLowerInvariant()
}

if (-not $tests.Contains($Case)) {
    throw "Unknown test case '$Case'. Valid: $($tests.Keys -join ', ')"
}

$selected = $tests[$Case]
Write-Host "`nRunning [$Case] $($selected.Name)" -ForegroundColor Green

# Clear any previous bisect overrides
foreach ($v in @('LARP_SHADER_OPT', 'LARP_BARRIER_MERGE', 'LARP_ZERO_GS', 'LARP_RT_BEHIND_CULL', 'LARP_RT_FAST_TRACE', 'LARP_ONE_QUEUE')) {
    Remove-Item "Env:$v" -ErrorAction SilentlyContinue
}

# Set project paths so save/cache/shaders match project build
$env:LARP_GAME_DIR = $gameDir
$env:LARP_DATA_DIR = $dataDir
$env:LARP_CACHE_DIR = $cacheDir
$shaderDir = Join-Path $repo 'target\shader-replace'
if (Test-Path -LiteralPath $shaderDir) {
    $env:LARP_SHADER_REPLACE = $shaderDir
}

$runtimeRoots = @((Join-Path $env:LOCALAPPDATA 'AmericasLauncher\sources\custom\target\release'))
if ($cfg.paths.larpExe) {
    $runtimeRoots += (Split-Path -Parent $cfg.paths.larpExe)
}
$runtimeRoots = $runtimeRoots | Where-Object { $_ -and (Test-Path -LiteralPath $_) }

foreach ($pair in @(
    @('LARP_DLSS_PATH', 'dlss'),
    @('LARP_FSR_PATH', 'fsr'),
    @('LARP_XESS_PATH', 'xess'),
    @('LARP_STREAMLINE_DIR', 'streamline')
)) {
    foreach ($r in $runtimeRoots) {
        $dir = Join-Path $r $pair[1]
        if (Test-Path -LiteralPath $dir) {
            Set-Item -Path "Env:$($pair[0])" -Value $dir
            break
        }
    }
}

foreach ($r in $runtimeRoots) {
    $mfg = Join-Path $r 'mfg\MFGUnlocker.dll'
    if (Test-Path -LiteralPath $mfg) {
        $env:LARP_MFG_UNLOCKER = $mfg
        break
    }
}

foreach ($entry in $selected.Env.GetEnumerator()) {
    Set-Item -Path "Env:$($entry.Key)" -Value $entry.Value
    Write-Host "  $($entry.Key)=$($entry.Value)" -ForegroundColor Yellow
}

Push-Location -LiteralPath $repo
try {
    & $larpExe run $gameExe --execute --console $console
} finally {
    Pop-Location
    foreach ($v in @('LARP_SHADER_OPT', 'LARP_BARRIER_MERGE', 'LARP_ZERO_GS', 'LARP_RT_BEHIND_CULL', 'LARP_RT_FAST_TRACE', 'LARP_ONE_QUEUE', 'LARP_DLSS_PATH', 'LARP_FSR_PATH', 'LARP_XESS_PATH', 'LARP_STREAMLINE_DIR', 'LARP_MFG_UNLOCKER')) {
        Remove-Item "Env:$v" -ErrorAction SilentlyContinue
    }
}
