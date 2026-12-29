# Installs a Facade Framework package into Windows test homes, the way the release check installs one: the release's
# own install.ps1, the package and SHA256SUMS, FACADE_HOME set, no PATH change and no activation.
# Usage: release.ps1 -Root <folder> -Version <x.y.z> -Homes <name>[,<name>...] [-Package <zip>]
# Without -Package it downloads the public release into <root>\releases\<version>\. With -Package it uses that zip,
# with SHA256SUMS and install.ps1 beside it (a CI package). Each test home is <root>\homes\<name>; RECEIPT, beside
# the package, records its hash, its Authenticode signers and what Facade reports.
param(
    [Parameter(Mandatory)] [string] $Root,
    [Parameter(Mandatory)] [string] $Version,
    [Parameter(Mandatory)] [string[]] $Homes,
    [string] $Package
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "bad version: $Version" }
$arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' }
$asset = "facade-framework-win32-$arch.zip"
if ($Package) {
    $Package = (Resolve-Path -LiteralPath $Package).Path
    $dir = Split-Path -Parent $Package
    $asset = Split-Path -Leaf $Package
} else {
    $dir = Join-Path $Root "releases\$Version"
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $base = if ($env:FACADE_RELEASES) { $env:FACADE_RELEASES } else { 'https://github.com/y5ez3g/facadecode/releases/download' }
    foreach ($file in 'install.ps1', 'SHA256SUMS', 'facade-framework-version.txt', $asset) {
        $path = Join-Path $dir $file
        if (-not (Test-Path -LiteralPath $path)) { Invoke-WebRequest -UseBasicParsing -Uri "$base/framework/$Version/$file" -OutFile $path }
    }
    $Package = Join-Path $dir $asset
}
$hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $Package).Hash.ToLowerInvariant()
$listed = Get-Content -LiteralPath (Join-Path $dir 'SHA256SUMS') | Where-Object { $_ -match "^([0-9a-fA-F]{64})  $([regex]::Escape($asset))$" } |
    ForEach-Object { $Matches[1].ToLowerInvariant() }
if ($listed -ne $hash) { throw "$asset does not match SHA256SUMS" }

$receipt = @("version=$Version", "package=$asset", "sha256=$hash")
foreach ($name in $Homes) {
    if ($name -notmatch '^[A-Za-z0-9][A-Za-z0-9._-]*$') { throw "bad home name: $name" }
    $home_ = Join-Path $Root "homes\$name"
    $work = Join-Path $Root "tmp\$name-$([guid]::NewGuid())"
    New-Item -ItemType Directory -Force -Path $work | Out-Null
    $saved = @{ FACADE_HOME = $env:FACADE_HOME; TEMP = $env:TEMP; TMP = $env:TMP }
    Get-ChildItem Env: | Where-Object { $_.Name -match '^(FACADE|CLAUDE)_' } | ForEach-Object { Remove-Item -LiteralPath "Env:$($_.Name)" }
    $env:FACADE_HOME = $home_
    $env:TEMP = $env:TMP = $work
    try {
        & (Join-Path $dir 'install.ps1') -Version $Version -Package $Package -NoPath -NoActivate
        $bin = Join-Path $home_ 'framework\bin'
        $reported = & "$bin\facade.exe" --version
        if ($LASTEXITCODE -ne 0) { throw "$name`: facade --version failed" }
    } finally {
        foreach ($key in $saved.Keys) {
            if ($null -eq $saved[$key]) { Remove-Item -LiteralPath "Env:$key" -ErrorAction SilentlyContinue }
            else { Set-Item -LiteralPath "Env:$key" -Value $saved[$key] }
        }
        Remove-Item -Recurse -Force -LiteralPath $work
    }
    $receipt += "home $name`: $reported"
    foreach ($exe in Get-ChildItem -LiteralPath $bin -Recurse -File | Where-Object { $_.Extension -in '.exe', '.dll' }) {
        $signature = Get-AuthenticodeSignature -LiteralPath $exe.FullName
        $receipt += "  $($exe.FullName.Substring($bin.Length + 1)): $($signature.Status) $($signature.SignerCertificate.Subject)"
    }
}
$receipt | Set-Content -LiteralPath (Join-Path $dir "RECEIPT-$Version.txt")
$receipt
