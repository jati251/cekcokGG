<#
.SYNOPSIS
Deploys the built cekcokgg.exe and shader-replace into an Americas Launcher Custom Runner slot.
.DESCRIPTION
Finds the newest built cekcokgg.exe (from dist\cekcokgg-win64 or target\*\release) and copies it
along with shader-replace into %LOCALAPPDATA%\AmericasLauncher\sources\<Slot>\target\release.
Also ensures runtime DLLs (copied from existing sources\vodka or sources\cekcokgg if missing),
.launcher-source, .al-exe.txt, and AmericasLauncher\config.json are configured so cekcokGG
appears in the Americas Launcher sidebar.
.PARAMETER Build
Compiles a release build of cekcokgg.exe (-C target-cpu=x86-64-v3, or -C target-cpu=native with -NativeCpu) before deploying.
.PARAMETER NativeCpu
When combined with -Build, compiles with -C target-cpu=native for the host CPU's exact instruction set.
.PARAMETER Slot
Americas Launcher custom runner slot ID: 'custom' (default), 'custom2', or 'custom3'.
.EXAMPLE
.\scripts\deploy-americas.ps1
.EXAMPLE
.\scripts\deploy-americas.ps1 -Build
.EXAMPLE
.\scripts\deploy-americas.ps1 -Slot custom2
#>
[CmdletBinding()]
param(
    [switch]$Build,
    [switch]$NativeCpu,
    [ValidateSet('custom', 'custom2', 'custom3', 'cekcokgg')]
    [string]$Slot = 'custom',
    [switch]$Help
)

$ErrorActionPreference = 'Stop'
if ($Help) {
    Get-Help $PSCommandPath -Detailed
    return
}

$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName

if ($Build) {
    $previousRustflags = [Environment]::GetEnvironmentVariable('RUSTFLAGS', 'Process')
    Push-Location -LiteralPath $repo
    try {
        $env:RUSTFLAGS = if ($NativeCpu) { '-C target-cpu=native' } else { '-C target-cpu=x86-64-v3' }
        cargo build --release --locked -p larp
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE." }
    } finally {
        Pop-Location
        [Environment]::SetEnvironmentVariable('RUSTFLAGS', $previousRustflags, 'Process')
    }
}

$exeCandidates = @(
    (Join-Path $repo 'dist\cekcokgg-win64\cekcokgg.exe'),
    (Join-Path $repo 'target\x86_64-pc-windows-msvc\release\cekcokgg.exe'),
    (Join-Path $repo 'target\release\cekcokgg.exe')
)
$exe = $exeCandidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
    Get-Item | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
if (-not $exe) { throw 'cekcokgg.exe not found. Run with -Build or .\scripts\build-release.ps1 first.' }

$shaderDir = if (Test-Path -LiteralPath (Join-Path $repo 'dist\cekcokgg-win64\shader-replace')) {
    Join-Path $repo 'dist\cekcokgg-win64\shader-replace'
} else {
    Join-Path $repo 'target\shader-replace'
}

$launcherRoot = Join-Path $env:LOCALAPPDATA 'AmericasLauncher'
$destRoot = Join-Path $launcherRoot "sources\$Slot"
$destRelease = Join-Path $destRoot 'target\release'
New-Item -ItemType Directory -Path $destRelease -Force | Out-Null

Copy-Item -LiteralPath $exe.FullName -Destination (Join-Path $destRelease 'cekcokgg.exe') -Force
if (Test-Path -LiteralPath $shaderDir) {
    $destShaders = Join-Path $destRelease 'shader-replace'
    New-Item -ItemType Directory -Path $destShaders -Force | Out-Null
    Copy-Item -Path (Join-Path $shaderDir '*') -Destination $destShaders -Recurse -Force
}

# Seed runtime DLLs/folders (SDL3, D3D12, DLSS, FSR, XeSS, Streamline, MFG) if missing
$runtimeItems = @('SDL3.dll', 'sdl3-license.txt', 'D3D12', 'dlss', 'dlss-int8', 'fsr', 'mfg', 'streamline', 'xess')
$seedDirs = @(
    (Join-Path $launcherRoot 'sources\cekcokgg\target\release'),
    (Join-Path $launcherRoot 'sources\vodka\target\release')
) | Where-Object { Test-Path -LiteralPath $_ -PathType Container }

foreach ($item in $runtimeItems) {
    $destItem = Join-Path $destRelease $item
    if (-not (Test-Path -LiteralPath $destItem)) {
        foreach ($seed in $seedDirs) {
            $srcItem = Join-Path $seed $item
            if (Test-Path -LiteralPath $srcItem) {
                Copy-Item -LiteralPath $srcItem -Destination $destItem -Recurse -Force
                break
            }
        }
    }
}

# Record built exe hint and launcher source metadata
$headSha = (git -C $repo rev-parse --short HEAD 2>$null)
if (-not $headSha) { $headSha = 'local' } else { $headSha = $headSha.Trim() }
$utf8NoBom = [System.Text.UTF8Encoding]::new($false)
[System.IO.File]::WriteAllText((Join-Path $destRoot '.al-exe.txt'), "target\release\cekcokgg.exe`n", $utf8NoBom)
$pkgVersion = (Get-Content -LiteralPath (Join-Path $repo 'launcher\package.json') -Raw | ConvertFrom-Json).version
if (-not $pkgVersion) { $pkgVersion = '0.2.1' }
$sourceMeta = @(
    'channel=local'
    "tag=v$pkgVersion-cekcokgg"
    "head=$headSha"
    "built=$headSha"
) -join "`n"
[System.IO.File]::WriteAllText((Join-Path $destRoot '.launcher-source'), "$sourceMeta`n", $utf8NoBom)

# Register the custom runner slot in AmericasLauncher\config.json so it appears in the menu
$configPath = Join-Path $launcherRoot 'config.json'
if ($Slot -ne 'cekcokgg' -and (Test-Path -LiteralPath $configPath -PathType Leaf)) {
    $cfg = Get-Content -LiteralPath $configPath -Raw | ConvertFrom-Json

    $added = [System.Collections.ArrayList]::new()
    if ($cfg.AddedCustomRunners) {
        foreach ($entry in $cfg.AddedCustomRunners) {
            [void]$added.Add($entry)
        }
    }
    if (-not $added.Contains($Slot)) { [void]$added.Add($Slot) }
    $cfg.AddedCustomRunners = @($added)

    if (-not $cfg.CustomRunnerNames) {
        $cfg | Add-Member -NotePropertyName CustomRunnerNames -NotePropertyValue ([pscustomobject]@{}) -Force
    }
    $cfg.CustomRunnerNames | Add-Member -NotePropertyName $Slot -NotePropertyValue 'cekcokGG' -Force

    $urlProp = switch ($Slot) {
        'custom'  { 'CustomRunnerGitUrl' }
        'custom2' { 'CustomRunner2GitUrl' }
        'custom3' { 'CustomRunner3GitUrl' }
    }
    $cfg | Add-Member -NotePropertyName $urlProp -NotePropertyValue 'https://github.com/jati251/cekcokGG' -Force

    if (-not $cfg.InstalledVersions) {
        $cfg | Add-Member -NotePropertyName InstalledVersions -NotePropertyValue ([pscustomobject]@{}) -Force
    }
    $cfg.InstalledVersions | Add-Member -NotePropertyName $Slot -NotePropertyValue $headSha -Force

    $json = $cfg | ConvertTo-Json -Depth 10
    [System.IO.File]::WriteAllText($configPath, $json, $utf8NoBom)
}

Write-Host "Deployed $($exe.FullName) -> $destRelease\cekcokgg.exe (slot: $Slot)"
