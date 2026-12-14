# build-windows.ps1 — единая точка входа Windows-сборки.
#
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -SkipInno
#   powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Rust
#
# Без -Rust собирается Python-версия из python\windows-build (PyInstaller + Inno).
# С -Rust — Rust-бинари через rust\packaging\build-windows.ps1 (движок установщика
# для Windows ещё не завершён, поэтому это заготовка).
#
# Дерево разделено на ветки:
#   * python\installer\     — Linux (engine.sh) и macOS (engine.py, build-mac.sh);
#   * python\windows-build\ — Windows (engine.py, win-диалоги, --engine-stage);
#   * rust\                 — Rust-порт.

param(
    [switch]$SkipInno,
    [switch]$Rust
)

$ErrorActionPreference = "Stop"
$Project = Split-Path -Parent $PSScriptRoot   # scripts/ -> корень репозитория

if ($Rust) {
    & (Join-Path $Project "rust\packaging\build-windows.ps1") -SkipInno:$SkipInno
    exit $LASTEXITCODE
}

$WindowsTree = Join-Path $Project "python\windows-build\windows\build.ps1"
if (-not (Test-Path -LiteralPath $WindowsTree)) {
    throw "Не найдено дерево Windows-сборки: $WindowsTree"
}

& $WindowsTree -SkipInno:$SkipInno
exit $LASTEXITCODE
