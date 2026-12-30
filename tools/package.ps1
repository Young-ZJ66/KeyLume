param(
    [switch]$SkipBuild,
    [string]$Iscc = ""
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$versionLine = Select-String -Path (Join-Path $root "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $versionLine) {
    throw "Cannot read version from Cargo.toml"
}
$version = $versionLine.Matches[0].Groups[1].Value

if (-not $SkipBuild) {
    cargo build --release
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build --release failed"
    }
}

if (-not $Iscc) {
    $candidates = @(
        (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
        (Join-Path ${env:ProgramFiles(x86)} "Inno Setup 6\ISCC.exe"),
        (Join-Path $env:ProgramFiles "Inno Setup 6\ISCC.exe"),
        "E:\Develop\Inno Setup\ISCC.exe"
    )
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path $candidate)) {
            $Iscc = $candidate
            break
        }
    }
    if (-not $Iscc) {
        $cmd = Get-Command "ISCC.exe" -ErrorAction SilentlyContinue
        if ($cmd) { $Iscc = $cmd.Source }
    }
}
if (-not $Iscc -or -not (Test-Path $Iscc)) {
    throw "Inno Setup (ISCC.exe) not found. Pass its path with -Iscc."
}

$dist = Join-Path $root "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null

& $Iscc "/DMyAppVersion=$version" (Join-Path $root "tools\keylume.iss")
if ($LASTEXITCODE -ne 0) {
    throw "Inno Setup compilation failed"
}

$stage = Join-Path $dist "portable\KeyLume"
if (Test-Path (Join-Path $dist "portable")) {
    Remove-Item -Recurse -Force (Join-Path $dist "portable")
}
New-Item -ItemType Directory -Force -Path $stage | Out-Null
Copy-Item (Join-Path $root "target\release\keylume.exe") (Join-Path $stage "keylume.exe")
Copy-Item (Join-Path $root "README.md") (Join-Path $stage "README.md")
Copy-Item (Join-Path $root "LICENSE") (Join-Path $stage "LICENSE")
New-Item -ItemType File -Path (Join-Path $stage "portable.flag") | Out-Null

$zip = Join-Path $dist "KeyLume-$version-portable.zip"
if (Test-Path $zip) {
    Remove-Item -Force $zip
}
Compress-Archive -Path $stage -DestinationPath $zip
Remove-Item -Recurse -Force (Join-Path $dist "portable")

$installer = Join-Path $dist "KeyLume-$version-setup.exe"
$portableHash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLowerInvariant()
$installerHash = (Get-FileHash $installer -Algorithm SHA256).Hash.ToLowerInvariant()
@(
    "$installerHash  KeyLume-$version-setup.exe"
    "$portableHash  KeyLume-$version-portable.zip"
) | Set-Content -Path (Join-Path $dist "SHA256SUMS.txt") -Encoding ascii

Write-Host "Packaged:"
Write-Host "  Installer: $installer"
Write-Host "  Portable:  $zip"
Write-Host "  Checksums: $(Join-Path $dist "SHA256SUMS.txt")"
