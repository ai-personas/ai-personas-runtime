# Compile a native single-file Windows installer (.exe) from a completed Windows
# desktop bundle using Inno Setup 6 (ISCC.exe).
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$BundleDir,
    [Parameter(Mandatory = $true)]
    [string]$OutputExe,
    [string]$Version = ""
)

$ErrorActionPreference = "Stop"

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$checkout = (Resolve-Path (Join-Path $scriptDir "..")).Path
$issPath = Join-Path $checkout "packaging\windows\personas.iss"

$resolvedBundle = (Resolve-Path $BundleDir).Path
if (-not (Test-Path -LiteralPath (Join-Path $resolvedBundle "bin\personas-desktop.exe") -PathType Leaf)) {
    throw "Missing bin\personas-desktop.exe in bundle: $resolvedBundle"
}

if ([string]::IsNullOrWhiteSpace($Version)) {
    $cargoToml = Get-Content -LiteralPath (Join-Path $checkout "Cargo.toml")
    foreach ($line in $cargoToml) {
        if ($line -match '^version\s*=\s*"([^"]+)"') {
            $Version = $Matches[1]
            break
        }
    }
    if ([string]::IsNullOrWhiteSpace($Version)) {
        $Version = "0.3.0"
    }
}

$iscc = $null
$cmd = Get-Command "ISCC.exe" -ErrorAction SilentlyContinue
if ($cmd) {
    $iscc = $cmd.Source
} else {
    foreach ($candidate in @(
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "${env:ProgramFiles}\Inno Setup 6\ISCC.exe",
        "${env:LOCALAPPDATA}\Programs\Inno Setup 6\ISCC.exe"
    )) {
        if ($candidate -and (Test-Path -LiteralPath $candidate -PathType Leaf)) {
            $iscc = $candidate
            break
        }
    }
}

if (-not $iscc) {
    throw "Inno Setup 6 (ISCC.exe) was not found. Install Inno Setup 6 or run choco install innosetup."
}

$outFull = [System.IO.Path]::GetFullPath($OutputExe)
$outDir = Split-Path -Parent $outFull
$outBase = [System.IO.Path]::GetFileNameWithoutExtension($outFull)
New-Item -ItemType Directory -Path $outDir -Force | Out-Null

& $iscc `
    "/Qp" `
    "/DMyAppVersion=$Version" `
    "/DSourceDir=$resolvedBundle" `
    "/DOutputDir=$outDir" `
    "/DOutputBaseFilename=$outBase" `
    $issPath

if ($LASTEXITCODE -ne 0) {
    throw "ISCC.exe failed with exit code $LASTEXITCODE"
}

if (-not (Test-Path -LiteralPath $outFull -PathType Leaf)) {
    throw "Expected installer was not produced: $outFull"
}

Write-Output "Windows installer: $outFull"
