param(
    [int]$Port = 4173,
    [string]$Theme = "",
    [switch]$Open
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$Exe = Join-Path $Root "target\debug\ui-viewer.exe"
$LiveExe = Join-Path $Root "target\debug\ui-viewer-live.exe"

$WatchPaths = @(
    (Join-Path $Root "apps\larp\src\bin"),
    (Join-Path $Root "crates\larp-gpu\src\overlay.rs"),
    (Join-Path $Root "crates\larp-gpu\src\overlay"),
    (Join-Path $Root "crates\larp-hle\src\settings.rs"),
    (Join-Path $Root "crates\larp-hle\src\settings")
)

function Get-WatchStamp {
    $latest = [DateTime]::MinValue
    foreach ($p in $WatchPaths) {
        if (Test-Path $p -PathType Leaf) {
            $t = (Get-Item $p).LastWriteTimeUtc
            if ($t -gt $latest) { $latest = $t }
        } elseif (Test-Path $p -PathType Container) {
            foreach ($f in Get-ChildItem -Path $p -Recurse -File -Include *.rs,*.html) {
                if ($f.LastWriteTimeUtc -gt $latest) { $latest = $f.LastWriteTimeUtc }
            }
        }
    }
    return $latest
}

$script:Proc = $null
$script:LauncherProc = $null

function Stop-Launcher {
    if ($script:LauncherProc -and !$script:LauncherProc.HasExited) {
        Stop-Process -Id $script:LauncherProc.Id -Force -ErrorAction SilentlyContinue
    }
    $script:LauncherProc = $null
}

function Start-Launcher {
    $launcherDir = Join-Path $Root "launcher"
    if (Test-Path (Join-Path $launcherDir "package.json")) {
        Write-Host "[ui-viewer:watch] Starting Launcher Vite HMR (http://127.0.0.1:1420/)..." -ForegroundColor Cyan
        $script:LauncherProc = Start-Process -FilePath "cmd.exe" `
            -ArgumentList "/c", "pnpm --dir `"$launcherDir`" dev" `
            -NoNewWindow -PassThru
    }
}

function Stop-Viewer {
    if ($script:Proc -and !$script:Proc.HasExited) {
        Stop-Process -Id $script:Proc.Id -Force -ErrorAction SilentlyContinue
        $script:Proc.WaitForExit(2000) | Out-Null
    }
    $script:Proc = $null
}

function Start-Viewer([bool]$OpenBrowser) {
    Copy-Item -Path $Exe -Destination $LiveExe -Force
    $argsList = @("--port", "$Port")
    if ($Theme -ne "") { $argsList += @("--theme", $Theme) }
    if ($OpenBrowser) { $argsList += "--open" }
    $script:Proc = Start-Process -FilePath $LiveExe -ArgumentList $argsList -NoNewWindow -PassThru
}

function Build-Viewer {
    Push-Location $Root
    try {
        & cargo build -p larp --features ui-viewer --bin ui-viewer
        return ($LASTEXITCODE -eq 0)
    } finally {
        Pop-Location
    }
}

try {
    Start-Launcher
    Write-Host "[ui-viewer:watch] Initial build..." -ForegroundColor Cyan
    if (Build-Viewer) {
        Start-Viewer $Open.IsPresent
    }
    $lastStamp = Get-WatchStamp
    Write-Host "[ui-viewer:watch] Watching overlay/settings/viewer files (Ctrl+C to stop)..." -ForegroundColor DarkGray

    while ($true) {
        Start-Sleep -Milliseconds 500
        $stamp = Get-WatchStamp
        if ($stamp -gt $lastStamp) {
            $lastStamp = $stamp
            Write-Host "`n[ui-viewer:watch] Change detected, rebuilding..." -ForegroundColor Yellow
            if (Build-Viewer) {
                Stop-Viewer
                Start-Viewer $false
                Write-Host "[ui-viewer:watch] Reloaded!" -ForegroundColor Green
            } else {
                Write-Host "[ui-viewer:watch] Build failed; waiting for next save..." -ForegroundColor Red
            }
        }
    }
} finally {
    Stop-Viewer
    Stop-Launcher
}
