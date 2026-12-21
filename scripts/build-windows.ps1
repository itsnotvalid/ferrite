# SPDX-License-Identifier: LicenseRef-MITNC-1.0
# Copyright (c) 2026 James Ng
#
# Builds standard Windows release distributions for Ferrite across BOTH x86_64 and ARM64:
#   - Standard GUI Installers:
#       dist/Ferrite-<version>-windows-x86_64-setup.exe
#       dist/Ferrite-<version>-windows-arm64-setup.exe
#   - Standalone Portable Archives:
#       dist/Ferrite-<version>-windows-x86_64-portable.zip
#       dist/Ferrite-<version>-windows-arm64-portable.zip
#
# Usage:
#   pwsh ./scripts/build-windows.ps1 -AllArch
#   pwsh ./scripts/build-windows.ps1 -Target x86_64-pc-windows-msvc

param(
    [string]$Target = "x86_64-pc-windows-msvc",
    [switch]$AllArch,
    [switch]$EnableVvc,
    [switch]$EnablePatentHdr,
    [string]$Version = "0.3.0"
)

$ErrorActionPreference = "Stop"
$RootDir = Split-Path -Parent $PSScriptRoot
Push-Location $RootDir

function Find-Iscc {
    $candidates = @(
        "ISCC.exe",
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "${env:ProgramFiles}\Inno Setup 6\ISCC.exe"
    )
    foreach ($c in $candidates) {
        if (Get-Command $c -ErrorAction SilentlyContinue) {
            return (Get-Command $c).Source
        }
        if (Test-Path $c) {
            return $c
        }
    }
    return $null
}

function Build-WinArch([string]$RustTarget, [string]$ArchLabel) {
    Write-Host "==> Building Ferrite for Windows $ArchLabel ($RustTarget)..."
    rustup target add $RustTarget
    $FeatureList = @()
    if ($EnableVvc) { $FeatureList += "vvc" }
    if ($EnablePatentHdr) { $FeatureList += "patent-hdr" }
    if ($FeatureList.Count -gt 0) {
        $Joined = $FeatureList -join ","
        cargo build --release -p ferrite-windows --target $RustTarget --features $Joined
    } else {
        cargo build --release -p ferrite-windows --target $RustTarget
    }

    $StageDir = Join-Path $RootDir "build\windows-$RustTarget"
    $DistDir  = Join-Path $RootDir "dist"
    New-Item -ItemType Directory -Force -Path $StageDir | Out-Null
    New-Item -ItemType Directory -Force -Path $DistDir  | Out-Null

    Copy-Item "target\$RustTarget\release\ferrite-windows.exe" (Join-Path $StageDir "Ferrite.exe") -Force
    Copy-Item "LICENSE"   (Join-Path $StageDir "LICENSE.txt") -Force
    Copy-Item "README.md" (Join-Path $StageDir "README.md") -Force

    # 1. Portable .zip archive
    $ZipPath = Join-Path $DistDir "Ferrite-$Version-windows-$ArchLabel-portable.zip"
    if (Test-Path $ZipPath) { Remove-Item $ZipPath -Force }
    Compress-Archive -Path "$StageDir\*" -DestinationPath $ZipPath -CompressionLevel Optimal
    Write-Host "==> Built Portable ZIP: $ZipPath"

    # 2. Standard Windows Setup.exe Installer (Inno Setup 6)
    $Iscc = Find-Iscc
    if ($null -ne $Iscc) {
        $IssPath = Join-Path $RootDir "apps\windows\installer.iss"
        & $Iscc "/Qp" "/DAppVersion=$Version" "/DAppArch=$ArchLabel" "/DBinDir=$StageDir" "/DOutDir=$DistDir" $IssPath
        if ($LASTEXITCODE -ne 0) {
            throw "ISCC.exe failed with exit code $LASTEXITCODE"
        }
        Write-Host "==> Built Standard Installer: $(Join-Path $DistDir "Ferrite-$Version-windows-$ArchLabel-setup.exe")"
    } else {
        Write-Warning "Inno Setup 6 (ISCC.exe) not found; skipped Setup.exe creation."
    }
}

try {
    Write-Host "==> Running Ferrite workspace unit tests..."
    cargo test --workspace

    if ($AllArch) {
        Build-WinArch -RustTarget "x86_64-pc-windows-msvc"  -ArchLabel "x86_64"
        Build-WinArch -RustTarget "aarch64-pc-windows-msvc" -ArchLabel "arm64"
    } else {
        $Label = if ($Target -like "aarch64*") { "arm64" } else { "x86_64" }
        Build-WinArch -RustTarget $Target -ArchLabel $Label
    }
} finally {
    Pop-Location
}
