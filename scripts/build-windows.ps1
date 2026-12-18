# build-windows.ps1 — единая точка входа Windows-сборки.
#
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -SkipInno
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Python
#
# По умолчанию собирается Rust-версия (актуальный функционал Linux 2.0.14+:
# демон, control, трей, панель-конфигуратор, установщик).
# -Python — устаревшая Python/Qt-сборка из installer\windows (PyInstaller).

param(
    [switch]$SkipInno,
    [switch]$Python
)

$ErrorActionPreference = "Stop"
$Project = Split-Path -Parent $PSScriptRoot   # scripts/ -> корень репозитория

if (-not $Python) {
    & (Join-Path $Project "rust\packaging\build-windows.ps1") -SkipInno:$SkipInno
    exit $LASTEXITCODE
}

$WindowsTree = Join-Path $Project "installer\windows\build.ps1"
if (-not (Test-Path -LiteralPath $WindowsTree)) {
    throw "Не найдено дерево Windows-сборки: $WindowsTree"
}

& $WindowsTree -SkipInno:$SkipInno
exit $LASTEXITCODE
