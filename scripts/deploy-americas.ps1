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
When combined with -Build (or -PgoGenerate / -PgoUse), compiles with -C target-cpu=native for the host CPU's exact instruction set.
.PARAMETER PgoGenerate
Stage 1 of two-stage PGO (implies -Build): compiles cekcokgg.exe with -Cprofile-generate=<target>\pgo-data
so running a gameplay session writes .profraw files for -PgoUse.
.PARAMETER PgoUse
Stage 2 of two-stage PGO (implies -Build): path to a merged .profdata file or a directory of .profraw files
(automatically merged via llvm-profdata) used with -Cprofile-use=<profdata> + Fat LTO.
.PARAMETER Slot
Americas Launcher custom runner slot ID: 'custom' (default), 'custom2', or 'custom3'.
.EXAMPLE
.\scripts\deploy-americas.ps1
.EXAMPLE
.\scripts\deploy-americas.ps1 -Build
.EXAMPLE
.\scripts\deploy-americas.ps1 -PgoGenerate -NativeCpu
.EXAMPLE
.\scripts\deploy-americas.ps1 -PgoUse target\pgo-data -NativeCpu
.EXAMPLE
.\scripts\deploy-americas.ps1 -Slot custom2
#>
[CmdletBinding()]
param(
    [switch]$Build,
    [switch]$NativeCpu,
    [switch]$PgoGenerate,
    [string]$PgoUse,
    [ValidateSet('custom', 'custom2', 'custom3', 'cekcokgg')]
    [string]$Slot = 'custom',
    [switch]$Help
)

$ErrorActionPreference = 'Stop'
if ($Help) {
    Get-Help $PSCommandPath -Detailed
    return
}
if ($PgoGenerate -and $PgoUse) {
    throw 'Specify either -PgoGenerate or -PgoUse, not both.'
}

function Find-LlvmProfdata {
    $command = Get-Command -Name llvm-profdata -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($command) { return $command.Source }

    $sysroot = (& rustc --print sysroot 2>$null)
    if ($LASTEXITCODE -eq 0 -and $sysroot) {
        $candidate = Join-Path $sysroot.Trim() 'lib\rustlib\x86_64-pc-windows-msvc\bin\llvm-profdata.exe'
        if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
    }
    throw "llvm-profdata.exe not found. Install it with 'rustup component add llvm-tools-preview' or pass a merged .profdata file to -PgoUse."
}

function Resolve-PgoProfile([string]$ProfilePath) {
    $resolved = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($ProfilePath)
    if (-not (Test-Path -LiteralPath $resolved)) {
        throw "PGO profile path '$resolved' does not exist."
    }
    if (Test-Path -LiteralPath $resolved -PathType Container) {
        $profraws = @(Get-ChildItem -LiteralPath $resolved -Filter '*.profraw' -File | Sort-Object Name)
        $merged = Join-Path $resolved 'merged.profdata'
        if ($profraws.Count -gt 0) {
            $llvmProfdata = Find-LlvmProfdata
            Write-Host "Merging $($profraws.Count) PGO .profraw file(s) into '$merged'..."
            $profrawArgs = @($profraws | ForEach-Object { $_.FullName })
            & $llvmProfdata merge -o $merged @profrawArgs
            if ($LASTEXITCODE -ne 0) {
                throw "llvm-profdata merge failed with exit code $LASTEXITCODE."
            }
            return $merged
        }
        if (Test-Path -LiteralPath $merged -PathType Leaf) {
            return $merged
        }
        throw "No .profraw or merged.profdata files found in '$resolved'. Run a -PgoGenerate build first."
    }
    return $resolved
}

$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName

if ($Build -or $PgoGenerate -or $PgoUse) {
    $savedEnv = @{
        RUSTFLAGS = [Environment]::GetEnvironmentVariable('RUSTFLAGS', 'Process')
        CARGO_ENCODED_RUSTFLAGS = [Environment]::GetEnvironmentVariable('CARGO_ENCODED_RUSTFLAGS', 'Process')
        CARGO_PROFILE_RELEASE_LTO = [Environment]::GetEnvironmentVariable('CARGO_PROFILE_RELEASE_LTO', 'Process')
        CARGO_PROFILE_RELEASE_CODEGEN_UNITS = [Environment]::GetEnvironmentVariable('CARGO_PROFILE_RELEASE_CODEGEN_UNITS', 'Process')
    }
    Push-Location -LiteralPath $repo
    try {
        $cpuFlag = if ($NativeCpu) { '-Ctarget-cpu=native' } else { '-Ctarget-cpu=x86-64-v3' }
        $encodedFlags = @($cpuFlag)
        if ($PgoGenerate) {
            $pgoBase = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo 'target' }
            $pgoOut = Join-Path $pgoBase 'pgo-data'
            New-Item -ItemType Directory -Path $pgoOut -Force | Out-Null
            $encodedFlags += "-Cprofile-generate=$pgoOut"
            $encodedFlags += '-Cllvm-args=-disable-vp=true'
            Write-Host "PGO stage 1 (generate): instrumented build will write .profraw files to '$pgoOut'."
        } elseif ($PgoUse) {
            $profdata = Resolve-PgoProfile $PgoUse
            $encodedFlags += "-Cprofile-use=$profdata"
            $encodedFlags += '-Cllvm-args=-pgo-warn-missing-function'
            [Environment]::SetEnvironmentVariable('CARGO_PROFILE_RELEASE_LTO', 'fat', 'Process')
            [Environment]::SetEnvironmentVariable('CARGO_PROFILE_RELEASE_CODEGEN_UNITS', '1', 'Process')
            Write-Host "PGO stage 2 (use): optimizing with Fat LTO + '$profdata'."
        }
        [Environment]::SetEnvironmentVariable('RUSTFLAGS', $null, 'Process')
        [Environment]::SetEnvironmentVariable('CARGO_ENCODED_RUSTFLAGS', ($encodedFlags -join [char]0x1f), 'Process')
        cargo build --release --locked -p larp
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE." }
    } finally {
        Pop-Location
        foreach ($key in $savedEnv.Keys) {
            [Environment]::SetEnvironmentVariable($key, $savedEnv[$key], 'Process')
        }
    }
}

$exeCandidates = @(
    (Join-Path $repo 'dist\cekcokgg-win64\cekcokgg.exe'),
    (Join-Path $repo 'target\x86_64-pc-windows-msvc\release\cekcokgg.exe'),
    (Join-Path $repo 'target\release\cekcokgg.exe')
)
if ($env:CARGO_TARGET_DIR) {
    $exeCandidates = @(
        (Join-Path $env:CARGO_TARGET_DIR 'x86_64-pc-windows-msvc\release\cekcokgg.exe'),
        (Join-Path $env:CARGO_TARGET_DIR 'release\cekcokgg.exe')
    ) + $exeCandidates
}
$exe = $exeCandidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
    Get-Item | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
if (-not $exe) { throw 'cekcokgg.exe not found. Run with -Build or .\scripts\build-release.ps1 first.' }

$targetShaders = Join-Path $repo 'target\shader-replace'
$distShaders = Join-Path $repo 'dist\cekcokgg-win64\shader-replace'
$shaderDir = if ($Build -or $PgoGenerate -or $PgoUse -or (Test-Path -LiteralPath $targetShaders)) {
    $targetShaders
} else {
    $distShaders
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
$srcLang = Join-Path $repo 'lang\id-ID'
if (Test-Path -LiteralPath $srcLang -PathType Container) {
    $destLang = Join-Path $destRelease 'lang\id-ID'
    New-Item -ItemType Directory -Path $destLang -Force | Out-Null
    Copy-Item -Path (Join-Path $srcLang '*.json') -Destination $destLang -Force
}
foreach ($docFile in @('README.md', 'CHANGELOG.md', 'LICENSE')) {
    $srcDoc = Join-Path $repo $docFile
    if (Test-Path -LiteralPath $srcDoc -PathType Leaf) {
        Copy-Item -LiteralPath $srcDoc -Destination (Join-Path $destRelease $docFile) -Force
    }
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
