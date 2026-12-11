<#
.SYNOPSIS
Deploys the built cekcokgg.exe and shader-replace into the Americas Launcher cekcokgg runner.
.DESCRIPTION
Finds the newest built cekcokgg.exe (from dist\cekcokgg-win64 or target\*\release) and copies it
along with shader-replace into %LOCALAPPDATA%\AmericasLauncher\sources\cekcokgg\target\release.
.PARAMETER Build
Compiles a release build of cekcokgg.exe (-C target-cpu=x86-64-v3) before deploying.
.EXAMPLE
.\scripts\deploy-americas.ps1
.EXAMPLE
.\scripts\deploy-americas.ps1 -Build
#>
[CmdletBinding()]
param(
    [switch]$Build,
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
        $env:RUSTFLAGS = '-C target-cpu=x86-64-v3'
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

$destRoot = Join-Path $env:LOCALAPPDATA 'AmericasLauncher\sources\cekcokgg'
$destRelease = Join-Path $destRoot 'target\release'
New-Item -ItemType Directory -Path $destRelease -Force | Out-Null

Copy-Item -LiteralPath $exe.FullName -Destination (Join-Path $destRelease 'cekcokgg.exe') -Force
if (Test-Path -LiteralPath $shaderDir) {
    $destShaders = Join-Path $destRelease 'shader-replace'
    New-Item -ItemType Directory -Path $destShaders -Force | Out-Null
    Copy-Item -Path (Join-Path $shaderDir '*') -Destination $destShaders -Recurse -Force
}

Write-Host "Deployed $($exe.FullName) -> $destRelease\cekcokgg.exe"
