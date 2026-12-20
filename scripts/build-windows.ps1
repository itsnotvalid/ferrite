# SPDX-License-Identifier: LicenseRef-MITNC-1.0
# Copyright (c) 2026 James Ng
#
# Builds Ferrite native Windows executable (ferrite-windows.exe) with zero external crates or DLLs
# (links Windows 10/11 SDK system libraries: winsqlite3, d3d11, mfplat, mfreadwrite, winhttp, user32, gdi32, dwmapi).
#
# Usage:
#   pwsh ./scripts/build-windows.ps1
#   pwsh ./scripts/build-windows.ps1 -Target aarch64-pc-windows-msvc

param(
    [string]$Target = "x86_64-pc-windows-msvc"
)

$ErrorActionPreference = "Stop"
$RootDir = Split-Path -Parent $PSScriptRoot
Push-Location $RootDir

try {
    Write-Host "==> Running Ferrite portable & workspace unit tests..."
    cargo test --workspace

    Write-Host "==> Building Ferrite for Windows ($Target)..."
    rustup target add $Target
    cargo build --release -p ferrite-windows --target $Target

    $OutDir = Join-Path $RootDir "build\windows-$Target"
    New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
    Copy-Item "target\$Target\release\ferrite-windows.exe" (Join-Path $OutDir "Ferrite.exe") -Force

    Write-Host "==> Built standalone Windows client: $(Join-Path $OutDir 'Ferrite.exe')"
} finally {
    Pop-Location
}
