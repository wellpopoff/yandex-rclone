# Build Windows version of Yandex.Disk (rclone).
#
# Requires: python, pip install pyqt6 pystray pillow pyinstaller
#           and Inno Setup 6 (iscc.exe in PATH) for the final .exe.
#
# Run from PowerShell:
#   powershell -ExecutionPolicy Bypass -File windows\build.ps1
#   powershell -ExecutionPolicy Bypass -File windows\build.ps1 -SkipInno

param(
    [switch]$SkipInno
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot   # installer/
Set-Location $Root

# Python-часть Windows-сборки (bin/, ui/, engine.py) лежит в python/installer,
# а Windows-специфика (build.ps1, .iss, icons) — здесь, в installer/windows/.
$PyTree = Join-Path (Split-Path -Parent $Root) "python\installer"
$PyBin  = Join-Path $PyTree "bin"
$PyUi   = Join-Path $PyTree "ui"

Write-Host "== 1. Icons =="
python windows\make_icons.py
if ($LASTEXITCODE -ne 0) { throw "icon generation failed" }
$Icons = Join-Path $Root "windows\icons"

Write-Host "== 2. PyInstaller =="
function Build-Exe {
    param(
        [string]$Name,
        [string]$Script,
        [string[]]$Extra = @()
    )
    $pyArgs = @("-m", "PyInstaller", "--onefile", "--noconfirm", "--clean",
                "--name", $Name,
                "--paths", $PyBin, "--paths", $PyTree,
                "--paths", (Join-Path $Root "bin"),
                "--distpath", (Join-Path $Root "dist"),
                "--workpath", (Join-Path $Root "build"),
                "--specpath", (Join-Path $Root "build"))
    $pyArgs += $Extra
    $pyArgs += $Script
    Write-Host "  > $Name"
    & python @pyArgs
    if ($LASTEXITCODE -ne 0) { throw "PyInstaller failed on $Name" }
}

$PLATFORM = @("--hidden-import", "yandex_rclone_platform")

Build-Exe "yandex-rclone-sync" "$PyBin\yandex-rclone-sync" (@(
    "--windowed", "--icon", "$Icons\yd-sync.ico") + $PLATFORM)

Build-Exe "yandex-rclone-tray" "$PyBin\yandex-rclone-tray-win" (@(
    "--windowed", "--icon", "$Icons\yd-idle.ico",
    "--hidden-import", "tray_settings",
    "--hidden-import", "pystray._win32",
    "--hidden-import", "PIL.Image") + $PLATFORM)

Build-Exe "yandex-rclone-control" "$PyBin\yandex-rclone-control" (@(
    "--icon", "$Icons\yd-idle.ico") + $PLATFORM)

Build-Exe "yandex-rclone-link" "$PyBin\yandex-rclone-link" (@(
    "--windowed", "--icon", "$Icons\yd-idle.ico") + $PLATFORM)

Build-Exe "yandex-rclone-menu" "$PyBin\yandex-rclone-menu" (@(
    "--windowed", "--icon", "$Icons\yd-idle.ico") + $PLATFORM)

Build-Exe "yandex-rclone-setup-oauth" "$PyBin\yandex-rclone-setup-oauth" (@(
    "--icon", "$Icons\yd-idle.ico") + $PLATFORM)

Build-Exe "yandex-rclone-setup-webdav" "$PyBin\yandex-rclone-setup-webdav" (@(
    "--icon", "$Icons\yd-idle.ico") + $PLATFORM)

Build-Exe "YandexDiskConfigurator" "$PyUi\main.py" (@(
    "--windowed", "--icon", "$Icons\yd-idle.ico",
    "--hidden-import", "engine") + $PLATFORM)

Write-Host "== 3. rclone.exe =="
# Downloaded by the installer (engine.py, deps stage) or placed here manually.
$RcloneZip = Join-Path $Root "windows\rclone.zip"
$RcloneExe = Join-Path $Root "dist\rclone.exe"
if (-not (Test-Path $RcloneExe)) {
    $arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "amd64" }
    $url = "https://downloads.rclone.org/rclone-current-windows-$arch.zip"
    Write-Host "  downloading rclone: $url"
    Invoke-WebRequest -Uri $url -OutFile $RcloneZip
    $Extract = Join-Path $Root "windows\rclone-extract"
    Expand-Archive -Path $RcloneZip -DestinationPath $Extract -Force
    $found = Get-ChildItem -Path $Extract -Filter "rclone.exe" -Recurse | Select-Object -First 1
    if (-not $found) { throw "rclone.exe not found in archive" }
    Copy-Item $found.FullName $RcloneExe
    Remove-Item $RcloneZip -ErrorAction SilentlyContinue
    Remove-Item $Extract -Recurse -Force -ErrorAction SilentlyContinue
} else {
    Write-Host "  rclone.exe already in dist"
}

Write-Host "== 4. Inno Setup =="
if (-not $SkipInno) {
    $iscc = Get-Command iscc.exe -ErrorAction SilentlyContinue
    if (-not $iscc) {
        $candidates = @(
            "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
            "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
            "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
        )
        $found = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
        if ($found) { $iscc = [pscustomobject]@{ Source = $found } }
    }
    if ($iscc) {
        & $iscc.Source windows\YandexDiskRclone.iss
        if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
    } else {
        Write-Warning "iscc.exe not found - skipping installer build"
    }
}

Write-Host "Done. Output: dist\"
