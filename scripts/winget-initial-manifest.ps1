param(
    [string]$Version,
    [string]$InstallerPath,
    [string]$Sha256,
    [string]$ReleaseDate = (Get-Date).ToUniversalTime().ToString('yyyy-MM-dd'),
    [string]$OutDir,
    [switch]$SkipValidate,
    [switch]$Submit
)

$ErrorActionPreference = 'Stop'

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$packageId = 'Unifan.MioClip'
$manifestVersion = '1.10.0'

if ([string]::IsNullOrWhiteSpace($Version)) {
    $nshConfig = Get-Content -Raw -LiteralPath (Join-Path $repoRoot 'nsh.json') | ConvertFrom-Json
    $Version = $nshConfig.version
}
$Version = $Version.TrimStart('v', 'V')
if ($Version -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') {
    throw "Invalid version '$Version'. Expected semantic version such as '0.5.0'."
}

if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $repoRoot "release\winget\manifests\u\Unifan\MioClip\$Version"
}

$installerUrl = "https://github.com/mioclip/mioclip/releases/download/v$Version/MioClip-$Version-windows-x86_64-setup.exe"
$releaseNotesUrl = "https://github.com/mioclip/mioclip/releases/tag/v$Version"

if (-not [string]::IsNullOrWhiteSpace($Sha256)) {
    if ($Sha256 -notmatch '^[0-9A-Fa-f]{64}$') {
        throw "Invalid -Sha256 value '$Sha256'. Expected 64 hex characters."
    }
    $hash = $Sha256.ToUpperInvariant()
} elseif (-not [string]::IsNullOrWhiteSpace($InstallerPath)) {
    if (-not (Test-Path -LiteralPath $InstallerPath)) {
        throw "Installer file not found: $InstallerPath"
    }
    $hash = (Get-FileHash -LiteralPath $InstallerPath -Algorithm SHA256).Hash.ToUpperInvariant()
} else {
    $tmpFile = Join-Path ([System.IO.Path]::GetTempPath()) "MioClip-$Version-windows-x86_64-setup-$([Guid]::NewGuid().ToString('N')).exe"
    try {
        Write-Host "Downloading $installerUrl ..."
        Invoke-WebRequest -Uri $installerUrl -OutFile $tmpFile -UseBasicParsing
        $hash = (Get-FileHash -LiteralPath $tmpFile -Algorithm SHA256).Hash.ToUpperInvariant()
    } finally {
        if (Test-Path -LiteralPath $tmpFile) {
            Remove-Item -LiteralPath $tmpFile -Force -ErrorAction SilentlyContinue
        }
    }
}

New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
$utf8NoBom = [System.Text.UTF8Encoding]::new($false)

$versionYaml = @"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.version.$manifestVersion.schema.json

PackageIdentifier: $packageId
PackageVersion: $Version
DefaultLocale: en-US
ManifestType: version
ManifestVersion: $manifestVersion
"@

$installerYaml = @"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.installer.$manifestVersion.schema.json

PackageIdentifier: $packageId
PackageVersion: $Version
InstallerType: inno
Scope: user
InstallerSwitches:
  Custom: /CURRENTUSER
UpgradeBehavior: install
MinimumOSVersion: 10.0.17763.0
AppsAndFeaturesEntries:
- DisplayName: MioClip
  Publisher: MioClip Team
  DisplayVersion: $Version
  ProductCode: com.unifan.mioclip_is1
Installers:
- Architecture: x64
  InstallerUrl: $installerUrl
  InstallerSha256: $hash
ManifestType: installer
ManifestVersion: $manifestVersion
ReleaseDate: $ReleaseDate
"@

$enLocaleYaml = @"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.defaultLocale.$manifestVersion.schema.json

PackageIdentifier: $packageId
PackageVersion: $Version
PackageLocale: en-US
Publisher: Unifan
PublisherUrl: https://mioclip.github.io/
PublisherSupportUrl: https://github.com/mioclip/mioclip/issues
PackageName: MioClip
PackageUrl: https://mioclip.github.io/
License: GPL-3.0-only
LicenseUrl: https://github.com/mioclip/mioclip/blob/main/LICENSE
ShortDescription: A lightweight, PopClip-inspired floating text action bar for Windows built with pure Rust.
Description: MioClip brings the PopClip workflow natively to Windows. Select text in any application to pop up a lightweight action bar right beside your cursor for searching, translating, copying, opening links, formatting code, or running QuickJS/shell extensions.
Moniker: mioclip
Tags:
- clipboard
- popclip
- productivity
- rust
- text-selection
- utility
ReleaseNotesUrl: $releaseNotesUrl
ManifestType: defaultLocale
ManifestVersion: $manifestVersion
"@

$zhLocaleYaml = @"
# yaml-language-server: `$schema=https://aka.ms/winget-manifest.locale.$manifestVersion.schema.json

PackageIdentifier: $packageId
PackageVersion: $Version
PackageLocale: zh-CN
Publisher: Unifan
PublisherUrl: https://mioclip.github.io/
PublisherSupportUrl: https://github.com/mioclip/mioclip/issues
PackageName: MioClip
PackageUrl: https://mioclip.github.io/
License: GPL-3.0-only
LicenseUrl: https://github.com/mioclip/mioclip/blob/main/LICENSE
ShortDescription: 基于纯 Rust 构建的轻量级 Windows 划词弹出工具条（PopClip 风格）。
Description: MioClip 将 PopClip 工作流原生带入 Windows。在任意应用中选中文本，光标旁即刻弹出轻量工具条，支持搜索、翻译、复制、打开链接、代码格式化，以及运行 QuickJS/Shell 自定义扩展。
Tags:
- 划词
- 工具条
- 剪贴板
- 效率
- popclip
- rust
ReleaseNotesUrl: $releaseNotesUrl
ManifestType: locale
ManifestVersion: $manifestVersion
"@

$files = [ordered]@{
    "$packageId.yaml"              = $versionYaml
    "$packageId.installer.yaml"    = $installerYaml
    "$packageId.locale.en-US.yaml" = $enLocaleYaml
    "$packageId.locale.zh-CN.yaml" = $zhLocaleYaml
}

foreach ($entry in $files.GetEnumerator()) {
    $content = $entry.Value.Replace("`r`n", "`n").TrimEnd() + "`n"
    [System.IO.File]::WriteAllText((Join-Path $OutDir $entry.Key), $content, $utf8NoBom)
}

Write-Host "Generated $($files.Count) WinGet manifest files in: $OutDir"
Write-Host "Installer SHA-256: $hash"

if (-not $SkipValidate) {
    $winget = Get-Command winget -ErrorAction SilentlyContinue
    if (-not $winget) {
        throw 'winget CLI not found. Re-run with -SkipValidate or install App Installer.'
    }
    Write-Host "Running: winget validate --manifest `"$OutDir`""
    & $winget.Source validate --manifest $OutDir
    if ($LASTEXITCODE -ne 0) {
        throw "winget validate failed with exit code $LASTEXITCODE"
    }
    Write-Host "winget validate passed."
}

if ($Submit) {
    $wingetCreate = Get-Command wingetcreate -ErrorAction SilentlyContinue
    $wcExe = if ($wingetCreate) {
        $wingetCreate.Source
    } else {
        $tmpWc = Join-Path ([System.IO.Path]::GetTempPath()) 'wingetcreate.exe'
        if (-not (Test-Path -LiteralPath $tmpWc)) {
            Write-Host "Downloading wingetcreate.exe ..."
            curl.exe -L --fail --silent --show-error https://aka.ms/wingetcreate/latest --output $tmpWc
            if ($LASTEXITCODE -ne 0) { throw "Failed to download wingetcreate.exe" }
        }
        $tmpWc
    }
    $submitArgs = @('submit', $OutDir)
    if (-not [string]::IsNullOrWhiteSpace($env:WINGET_GITHUB_TOKEN)) {
        $submitArgs += @('--token', $env:WINGET_GITHUB_TOKEN)
    }
    Write-Host "Running: $wcExe $($submitArgs[0]) `"$OutDir`" ..."
    $env:DOTNET_ROLL_FORWARD = 'Major'
    & $wcExe @submitArgs
    if ($LASTEXITCODE -ne 0) {
        throw "wingetcreate submit failed with exit code $LASTEXITCODE"
    }
}
