[CmdletBinding()]
param(
    [switch]$Launcher,
    [switch]$SkipExe,
    [switch]$NativeCpu,
    [string]$PortableDir = 'C:\Games\Grand Theft Auto VI\cekcokGG'
)

$ErrorActionPreference = 'Stop'
$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$shortcutDir = Join-Path $env:LOCALAPPDATA 'AmericasLauncher\sources\custom\target\release'

Push-Location -LiteralPath $repo
try {
    if (-not $SkipExe) {
        $deployArgs = @{ Build = $true }
        if ($NativeCpu) { $deployArgs['NativeCpu'] = $true }
        & (Join-Path $PSScriptRoot 'deploy-americas.ps1') @deployArgs
        if ($LASTEXITCODE -ne 0) { throw "deploy-americas.ps1 failed ($LASTEXITCODE)" }

        $builtExe = Join-Path $repo 'target\release\cekcokgg.exe'
        $builtShaders = Join-Path $repo 'target\shader-replace'
        if ($PortableDir -and (Test-Path -LiteralPath $PortableDir)) {
            Copy-Item -LiteralPath $builtExe -Destination (Join-Path $PortableDir 'cekcokgg.exe') -Force
            if (Test-Path -LiteralPath $builtShaders -PathType Container) {
                $destShaders = Join-Path $PortableDir 'shader-replace'
                if (-not (Test-Path -LiteralPath $destShaders -PathType Container)) {
                    New-Item -ItemType Directory -Path $destShaders -Force | Out-Null
                }
                # Parse retired shaders so deploy matches release packaging and does not trigger retired-shader warnings.
                $retiredShaders = @()
                $retiredRsPath = Join-Path $repo 'crates\larp-gpu\src\retired_shaders.rs'
                if (Test-Path -LiteralPath $retiredRsPath -PathType Leaf) {
                    $retiredRs = Get-Content -Raw -LiteralPath $retiredRsPath
                    $retiredBlock = [regex]::Match($retiredRs, '(?s)const RETIRED:\s*&\[&str\]\s*=\s*&\[(.*?)\];').Groups[1].Value
                    $retiredShaders = @([regex]::Matches($retiredBlock, '"([0-9a-f]{16}\.(?:compute|pixel|vertex|mesh))"') |
                        ForEach-Object { $_.Groups[1].Value.ToLowerInvariant() })
                }
                $isRetired = {
                    param([string]$fileName)
                    $stem = [IO.Path]::GetFileNameWithoutExtension($fileName).ToLowerInvariant()
                    $retiredShaders -contains $stem
                }

                # Remove stale or retired shader metadata/files from destination
                Get-ChildItem -LiteralPath $destShaders -File | Where-Object {
                    (& $isRetired $_.Name) -or -not (Test-Path -LiteralPath (Join-Path $builtShaders $_.Name) -PathType Leaf)
                } | Remove-Item -Force

                # Copy active root shader files (excluding retired ones) and subdirectories (e.g. nvidia-od)
                Get-ChildItem -LiteralPath $builtShaders -File | Where-Object {
                    -not (& $isRetired $_.Name)
                } | ForEach-Object {
                    Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $destShaders $_.Name) -Force
                }
                Get-ChildItem -LiteralPath $builtShaders -Directory | ForEach-Object {
                    Copy-Item -LiteralPath $_.FullName -Destination $destShaders -Recurse -Force
                }
            }
        }
    }

    foreach ($docFile in @('README.md', 'CHANGELOG.md', 'LICENSE')) {
        $srcDoc = Join-Path $repo $docFile
        if (Test-Path -LiteralPath $srcDoc -PathType Leaf) {
            foreach ($docBase in @($PortableDir, $shortcutDir)) {
                if ($docBase -and (Test-Path -LiteralPath $docBase -PathType Container)) {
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
        if ($PortableDir -and (Test-Path -LiteralPath $PortableDir)) {
            Copy-Item -LiteralPath $builtLauncher -Destination (Join-Path $PortableDir 'cekcokgg-launcher.exe') -Force
            if (Test-Path -LiteralPath $launcherIcon) {
                Copy-Item -LiteralPath $launcherIcon -Destination (Join-Path $PortableDir 'cekcokgg.ico') -Force
            }
        }
    }

    Write-Host "`nDeployed:" -ForegroundColor Green
    $deployedPaths = @(
        (Join-Path $shortcutDir 'cekcokgg.exe'),
        (Join-Path $shortcutDir 'cekcokgg-launcher.exe')
    )
    if ($PortableDir) {
        $deployedPaths += (Join-Path $PortableDir 'cekcokgg.exe')
        $deployedPaths += (Join-Path $PortableDir 'cekcokgg-launcher.exe')
    }
    Get-Item $deployedPaths -ErrorAction SilentlyContinue | Select-Object FullName, Length, LastWriteTime | Format-Table -AutoSize
} finally {
    Pop-Location
}
