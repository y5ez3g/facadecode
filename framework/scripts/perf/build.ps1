# Builds Facade's test programs on Windows from a source archive of this repository (git archive --format=tar.gz).
# Usage: build.ps1 -Root <folder> -Archive <tar.gz> -Stamp <commit time>.<commit> [-Programs <name>[,<name>...]]
# The source goes to <root>\src\<commit>, the programs (facade-stress and facade-fakecli by default) to
# <root>\builds\<commit>\ with a BUILD file. One target folder, <root>\target, is shared by every build. Facade itself
# comes from signed packages only, so it is not built here.
param(
    [Parameter(Mandatory)] [string] $Root,
    [Parameter(Mandatory)] [string] $Archive,
    [Parameter(Mandatory)] [string] $Stamp,
    [string[]] $Programs = @('facade-stress', 'facade-fakecli')
)
$ErrorActionPreference = 'Stop'
$commit = ($Stamp -split '\.', 2)[1]
if ($commit -notmatch '^[0-9a-f]{7,40}$') { throw "bad build stamp: $Stamp" }
$src = Join-Path $Root "src\$commit"
if (Test-Path -LiteralPath $src) { Remove-Item -Recurse -Force -LiteralPath $src }
New-Item -ItemType Directory -Force -Path $src | Out-Null
tar -xzf $Archive -C $src
if ($LASTEXITCODE -ne 0) { throw 'tar failed' }
$env:CARGO_TARGET_DIR = Join-Path $Root 'target'
$env:CARGO_INCREMENTAL = '0'
if (-not $env:CARGO_BUILD_JOBS) { $env:CARGO_BUILD_JOBS = '2' }
$env:FACADE_BUILD = $Stamp
$started = Get-Date
Push-Location (Join-Path $src 'framework')
try {
    $bins = $Programs | ForEach-Object { '--bin'; $_ }
    cargo build --quiet --release --locked -p facade-scenarios @bins
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
} finally { Pop-Location }
$out = Join-Path $Root "builds\$commit"
if (Test-Path -LiteralPath $out) { Remove-Item -Recurse -Force -LiteralPath $out }
New-Item -ItemType Directory -Force -Path $out | Out-Null
foreach ($program in $Programs) { Copy-Item -LiteralPath (Join-Path $env:CARGO_TARGET_DIR "release\$program.exe") -Destination $out }
@(
    "build=$Stamp",
    "rustc=$(rustc --version)",
    "built=$((Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ'))",
    "seconds=$([int]((Get-Date) - $started).TotalSeconds)"
) | Set-Content -LiteralPath (Join-Path $out 'BUILD')
Get-Content -LiteralPath (Join-Path $out 'BUILD')
"programs: $out"
