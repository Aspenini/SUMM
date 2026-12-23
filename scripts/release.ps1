# Builds the release files into dist/: the Windows ZIP, the signed Android APK and SHA256SUMS.txt.
# The version comes from the root Cargo.toml.
param(
    [switch]$SkipAndroid,
    # Signing settings to use instead of apps/android/keystore.properties.
    [string]$KeystoreProperties = ''
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$android = Join-Path $root 'apps\android'
$dist = Join-Path $root 'dist'

function Assert-Success([string]$what) {
    if ($LASTEXITCODE -ne 0) { throw "$what failed (exit code $LASTEXITCODE)" }
}

# Lists the crates an app links and the licence files they ship.
function Write-ThirdPartyNotices([string]$out, [string[]]$treeArgs, [string]$extra) {
    $used = @{}
    & cargo tree --locked -e normal --prefix none --format '{p}' @treeArgs | ForEach-Object {
        if ($_ -match '^(\S+) v(\S+)') { $used["$($Matches[1]) $($Matches[2])"] = $true }
    }
    Assert-Success 'cargo tree'
    $sb = New-Object System.Text.StringBuilder
    [void]$sb.AppendLine("SUMM includes the third-party software below.`r`n")
    if ($extra) { [void]$sb.AppendLine($extra + "`r`n") }
    foreach ($p in ($metadata.packages | Where-Object { $_.source -and $used.ContainsKey("$($_.name) $($_.version)") } | Sort-Object { $_.name })) {
        [void]$sb.AppendLine(('=' * 78) + "`r`n$($p.name) $($p.version)`r`nLicense: $($p.license)`r`n$($p.repository)`r`n")
        $dir = Split-Path $p.manifest_path -Parent
        $files = @(Get-ChildItem $dir -File | Where-Object { $_.Name -match '^(LICEN[SC]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)' })
        if (Test-Path "$dir\LICENSES") { $files += Get-ChildItem "$dir\LICENSES" -File }
        if (Test-Path "$dir\vendor\unrar\license.txt") { $files += Get-Item "$dir\vendor\unrar\license.txt" }
        foreach ($f in $files) { [void]$sb.AppendLine("--- $($f.Name)`r`n" + [IO.File]::ReadAllText($f.FullName) + "`r`n") }
    }
    [IO.File]::WriteAllText($out, $sb.ToString())
}

Push-Location $root
try {
    # ConvertFrom-Json in Windows PowerShell rejects keys that differ only by case ("USB" and "usb").
    Add-Type -AssemblyName System.Web.Extensions
    $json = New-Object System.Web.Script.Serialization.JavaScriptSerializer
    $json.MaxJsonLength = [int]::MaxValue
    $raw = (& cargo metadata --format-version 1 --locked) -join "`n"
    Assert-Success 'cargo metadata'
    $metadata = $json.DeserializeObject($raw)
    $version = ($metadata.packages | Where-Object { $_.name -eq 'summ-desktop' }).version
    New-Item -ItemType Directory -Force $dist | Out-Null

    $props = if ($KeystoreProperties) { (Resolve-Path $KeystoreProperties).Path } else { Join-Path $android 'keystore.properties' }
    if (-not $SkipAndroid -and -not (Test-Path $props)) {
        throw "No signing settings at $props. Copy keystore.properties.example there and fill it in, or pass -SkipAndroid."
    }

    # Windows
    & cargo build --locked -p summ-desktop --release
    Assert-Success 'Desktop build'
    $name = "SUMM-$version-windows-x86_64"
    $stage = Join-Path $root "target\package\$name"
    New-Item -ItemType Directory -Force $stage | Out-Null
    Copy-Item 'target\release\summ.exe' "$stage\SUMM.exe" -Force
    Copy-Item 'LICENSE' "$stage\LICENSE.txt" -Force
    Write-ThirdPartyNotices "$stage\THIRD-PARTY-LICENSES.txt" @('-p', 'summ-desktop', '--target', 'x86_64-pc-windows-msvc') ''
    # Windows' own tar; Compress-Archive in Windows PowerShell writes backslashes into the ZIP.
    & "$env:SystemRoot\System32\tar.exe" -a -c -f "$dist\$name.zip" -C (Split-Path $stage -Parent) $name
    Assert-Success 'Packaging'
    $outputs = @("$name.zip")

    # Android (arm64, the only ABI of the supported devices)
    if (-not $SkipAndroid) {
        $apk = "$android\app\build\outputs\apk\release\app-release.apk"
        if (Test-Path $apk) { Remove-Item $apk }
        Push-Location $android
        try {
            & .\gradlew.bat assembleRelease '-Psumm.abis=arm64-v8a' "-Psumm.keystoreProperties=$props"
            Assert-Success 'Android build'
        } finally { Pop-Location }
        $sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { "$env:LOCALAPPDATA\Android\Sdk" }
        $tools = Get-ChildItem "$sdk\build-tools" -Directory | Sort-Object { [version]($_.Name -replace '-.*') } | Select-Object -Last 1
        & "$($tools.FullName)\apksigner.bat" verify --print-certs $apk
        Assert-Success 'APK signature check'
        Copy-Item $apk "$dist\SUMM-$version-android-arm64.apk" -Force
        $javaLibs = "The Android app also includes AndroidX, Material Components, Kotlin and kotlinx.coroutines`r`n(Apache License 2.0) and JNA (Apache License 2.0 or LGPL 2.1 or later)."
        Write-ThirdPartyNotices "$dist\SUMM-$version-android-THIRD-PARTY-LICENSES.txt" @('-p', 'summ-ffi', '--target', 'aarch64-linux-android') $javaLibs
        $outputs += "SUMM-$version-android-arm64.apk", "SUMM-$version-android-THIRD-PARTY-LICENSES.txt"
    }

    $sums = $outputs | ForEach-Object { "$((Get-FileHash "$dist\$_" -Algorithm SHA256).Hash.ToLower())  $_" }
    [IO.File]::WriteAllText("$dist\SHA256SUMS.txt", ($sums -join "`n") + "`n")
    Write-Host "`nRelease files in ${dist}:"
    $sums | ForEach-Object { Write-Host $_ }
} finally { Pop-Location }
