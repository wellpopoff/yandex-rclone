# build-windows.ps1 - Rust-based Windows installer build for yandex-rclone.
#
# Produces installer\dist\*.exe and, unless -SkipInno, the Inno Setup .exe.
# This is the Rust counterpart of installer\windows\build.ps1 (Python/PyInstaller).
#
# Run from PowerShell:
#   powershell -ExecutionPolicy Bypass -File rust\packaging\build-windows.ps1
#   powershell -ExecutionPolicy Bypass -File rust\packaging\build-windows.ps1 -SkipInno

param(
    [switch]$SkipInno,
    [string]$TargetDir = $env:CARGO_TARGET_DIR
)

$ErrorActionPreference = "Stop"

$Project = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)   # rust/packaging -> project
$Windows = Join-Path $Project "installer"
$Dist = Join-Path $Windows "dist"
$Manifest = Join-Path $Project "rust\Cargo.toml"
$VersionFile = Join-Path $Project "python\installer\VERSION"

if (-not (Test-Path -LiteralPath $Manifest)) {
    throw "Rust workspace not found: $Manifest"
}
if (-not (Test-Path -LiteralPath $VersionFile)) {
    throw "VERSION not found: $VersionFile"
}
$Version = (Get-Content -LiteralPath $VersionFile -Encoding UTF8 -Raw).Trim()

# --- cargo ---
$Cargo = $env:CARGO
if (-not $Cargo) {
    $cmd = Get-Command cargo -ErrorAction SilentlyContinue
    if ($cmd) { $Cargo = $cmd.Source }
}
if (-not $Cargo) {
    $guess = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
    if (Test-Path $guess) { $Cargo = $guess }
}
if (-not $Cargo) {
    throw "cargo not found. Install Rust (https://rustup.rs) or set CARGO."
}

if (-not $TargetDir) {
    $base = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { $env:USERPROFILE }
    $TargetDir = Join-Path $base "yandex-rclone-rust"
}
$env:CARGO_TARGET_DIR = $TargetDir

# Статический CRT: exe не должны требовать VCRUNTIME140.dll (VC++ Redistributable).
# То же самое задано в .cargo/config.toml, но здесь явно — на случай запуска
# из каталога вне репозитория, где Cargo не видит конфиг.
if ($env:RUSTFLAGS -notmatch 'crt-static') {
    $env:RUSTFLAGS = (@($env:RUSTFLAGS, '-C target-feature=+crt-static') |
        Where-Object { $_ }) -join ' '
}

Write-Host "== 1. cargo build --release =="
& $Cargo build --release --manifest-path $Manifest
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

$Release = Join-Path $TargetDir "release"
New-Item -ItemType Directory -Force $Dist | Out-Null

$names = @(
    "sync", "control", "link", "tray",
    "setup-oauth", "setup-webdav",
    "installer", "installer-gui"
)
foreach ($name in $names) {
    $src = Join-Path $Release "yandex-rclone-$name.exe"
    if (-not (Test-Path $src)) { throw "not built: $src" }
    Copy-Item $src $Dist -Force
}

# Context-menu entry: same CLI as link.
Copy-Item (Join-Path $Release "yandex-rclone-link.exe") `
    (Join-Path $Dist "yandex-rclone-menu.exe") -Force

# Inno Setup expects the configurator under this name.
Copy-Item (Join-Path $Release "yandex-rclone-installer-gui.exe") `
    (Join-Path $Dist "YandexDiskConfigurator.exe") -Force

Write-Host "Rust Windows engine: check/folders/install/uninstall + tray"

# --- проверка зависимостей ---
Write-Host "== 2. Проверка зависимостей =="
foreach ($exe in Get-ChildItem $Dist -Filter *.exe) {
    $text = [System.Text.Encoding]::ASCII.GetString(
        [System.IO.File]::ReadAllBytes($exe.FullName))
    if ($text.Contains("VCRUNTIME140.dll")) {
        throw ("{0}: динамический CRT. Нужен флаг -C target-feature=+crt-static." -f $exe.Name)
    }
}
Write-Host "  внешних DLL нет (статический CRT)"

# --- rclone.exe ---
Write-Host "== 3. rclone.exe =="
$RcloneExe = Join-Path $Dist "rclone.exe"
if (-not (Test-Path $RcloneExe)) {
    $arch = if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { "arm64" } else { "amd64" }
    $url = "https://downloads.rclone.org/rclone-current-windows-$arch.zip"
    $zip = Join-Path $env:TEMP "rclone-$arch.zip"
    $extract = Join-Path $env:TEMP "rclone-extract-$arch"
    Write-Host "  downloading rclone: $url"
    Invoke-WebRequest -Uri $url -OutFile $zip
    Expand-Archive -Path $zip -DestinationPath $extract -Force
    $found = Get-ChildItem -Path $extract -Filter "rclone.exe" -Recurse | Select-Object -First 1
    if (-not $found) { throw "rclone.exe not found in archive" }
    Copy-Item $found.FullName $RcloneExe
    Remove-Item $zip -ErrorAction SilentlyContinue
    Remove-Item $extract -Recurse -Force -ErrorAction SilentlyContinue
} else {
    Write-Host "  rclone.exe already in dist"
}

# --- Inno Setup ---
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
        & $iscc.Source "/DMyAppVersion=$Version" (Join-Path $Windows "windows\YandexDiskRclone.iss")
        if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
    } else {
        Write-Warning "iscc.exe not found - skipping installer build"
    }
}
$SetupPath = Join-Path $Dist ("YandexDiskRclone-Setup-{0}.exe" -f $Version)
if (Test-Path -LiteralPath $SetupPath) {
    $Hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $SetupPath).Hash.ToLower()
    $SumsPath = Join-Path $Dist "SHA256SUMS"
    $Name = Split-Path -Leaf $SetupPath
    $lines = @()
    if (Test-Path -LiteralPath $SumsPath) {
        $lines = @(Get-Content -LiteralPath $SumsPath -Encoding UTF8 |
            Where-Object { $_ -and ($_ -notmatch [regex]::Escape($Name)) })
    }
    $lines += ("{0}  {1}" -f $Hash, $Name)
    Set-Content -LiteralPath $SumsPath -Value $lines -Encoding UTF8
    Write-Host "SHA256: $Hash  $Name"
}
Write-Host "Done. Output: $Dist"
