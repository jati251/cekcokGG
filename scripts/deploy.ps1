[CmdletBinding()]
param(
    [switch]$Launcher,
    [switch]$SkipExe,
    [switch]$NativeCpu
)

$ErrorActionPreference = 'Stop'
$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$portableDir = 'C:\Games\Grand Theft Auto VI\cekcokGG-v0.3.0'
$shortcutDir = Join-Path $env:LOCALAPPDATA 'AmericasLauncher\sources\custom\target\release'

Push-Location -LiteralPath $repo
try {
    if (-not $SkipExe) {
        $deployArgs = @{ Build = $true }
        if ($NativeCpu) { $deployArgs['NativeCpu'] = $true }
        & (Join-Path $PSScriptRoot 'deploy-americas.ps1') @deployArgs
        if ($LASTEXITCODE -ne 0) { throw "deploy-americas.ps1 failed ($LASTEXITCODE)" }

        $builtExe = Join-Path $repo 'target\release\cekcokgg.exe'
        if (Test-Path -LiteralPath $portableDir) {
            Copy-Item -LiteralPath $builtExe -Destination (Join-Path $portableDir 'cekcokgg.exe') -Force
        }
    }

    $srcLang = Join-Path $repo 'lang\id-ID'
    if (Test-Path -LiteralPath $srcLang -PathType Container) {
        foreach ($langBase in @($portableDir, $shortcutDir, (Join-Path $env:LOCALAPPDATA 'cekcokgg\data'))) {
            if (Test-Path -LiteralPath $langBase -PathType Container) {
                $destLang = Join-Path $langBase 'lang\id-ID'
                New-Item -ItemType Directory -Path $destLang -Force | Out-Null
                Copy-Item -Path (Join-Path $srcLang '*.json') -Destination $destLang -Force
            }
        }
    }

    foreach ($docFile in @('README.md', 'CHANGELOG.md', 'LICENSE')) {
        $srcDoc = Join-Path $repo $docFile
        if (Test-Path -LiteralPath $srcDoc -PathType Leaf) {
            foreach ($docBase in @($portableDir, $shortcutDir)) {
                if (Test-Path -LiteralPath $docBase -PathType Container) {
                    Copy-Item -LiteralPath $srcDoc -Destination (Join-Path $docBase $docFile) -Force
                }
            }
        }
    }

    if ($Launcher) {
        Push-Location -LiteralPath (Join-Path $repo 'launcher')
        try {
            pnpm build
            if ($LASTEXITCODE -ne 0) { throw "pnpm build failed ($LASTEXITCODE)" }
            cargo build --release --locked --manifest-path 'src-tauri\Cargo.toml'
            if ($LASTEXITCODE -ne 0) { throw "launcher cargo build failed ($LASTEXITCODE)" }
        } finally {
            Pop-Location
        }

        $builtLauncher = Join-Path $repo 'launcher\src-tauri\target\release\larp-launcher.exe'
        $launcherIcon = Join-Path $repo 'launcher\src-tauri\icons\icon.ico'
        if (Test-Path -LiteralPath $shortcutDir) {
            Copy-Item -LiteralPath $builtLauncher -Destination (Join-Path $shortcutDir 'cekcokgg-launcher.exe') -Force
            if (Test-Path -LiteralPath $launcherIcon) {
                Copy-Item -LiteralPath $launcherIcon -Destination (Join-Path $shortcutDir 'cekcokgg.ico') -Force
            }
        }
        if (Test-Path -LiteralPath $portableDir) {
            Copy-Item -LiteralPath $builtLauncher -Destination (Join-Path $portableDir 'cekcokgg-launcher.exe') -Force
            if (Test-Path -LiteralPath $launcherIcon) {
                Copy-Item -LiteralPath $launcherIcon -Destination (Join-Path $portableDir 'cekcokgg.ico') -Force
            }
        }
    }

    Write-Host "`nDeployed:" -ForegroundColor Green
    Get-Item @(
        (Join-Path $shortcutDir 'cekcokgg.exe'),
        (Join-Path $shortcutDir 'cekcokgg-launcher.exe'),
        (Join-Path $portableDir 'cekcokgg.exe'),
        (Join-Path $portableDir 'cekcokgg-launcher.exe')
    ) -ErrorAction SilentlyContinue | Select-Object FullName, Length, LastWriteTime | Format-Table -AutoSize
} finally {
    Pop-Location
}
