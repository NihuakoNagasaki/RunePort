param([switch]$Online)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$oldPath = $env:PATH
$oldCargoHome = $env:CARGO_HOME
Push-Location -LiteralPath $root
try {
    $cargoArgs = @('build', '--release', '--locked')
    if (Test-Path -LiteralPath (Join-Path $root '.tools\fast\bin\cargo.exe')) {
        $env:PATH = "$root\.tools\fast\bin;$root\.tools\mingw64\bin;$env:PATH"
        $env:CARGO_HOME = Join-Path $root '.tools\cargo'
        if (-not $Online) { $cargoArgs += '--offline' }
    }
    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) { throw 'Release build failed.' }
    $source = Join-Path $root 'target\release\runeport.exe'
    $bytes = [IO.File]::ReadAllBytes($source)
    $pe = [BitConverter]::ToInt32($bytes, 0x3c)
    if ([BitConverter]::ToUInt32($bytes, $pe) -ne 0x4550 -or
        [BitConverter]::ToUInt16($bytes, $pe + 4) -ne 0x8664) {
        throw 'Expected an x64 Windows PE executable.'
    }
    $manifest = Get-Content -Raw -LiteralPath 'Cargo.toml'
    $version = [regex]::Match($manifest, '(?m)^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"').Groups[1].Value
    if (-not $version) { throw 'No package version found.' }
    $dist = Join-Path $root 'dist'
    New-Item -ItemType Directory -Path $dist -Force | Out-Null
    $name = "RunePort-Rust-$version-x64.exe"
    $artifact = Join-Path $dist $name
    Copy-Item -LiteralPath $source -Destination $artifact -Force
    $hash = (Get-FileHash -LiteralPath $artifact -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $name" | Set-Content -Encoding ascii -LiteralPath (Join-Path $dist 'SHA256SUMS.txt')
    Get-Item -LiteralPath $artifact | Select-Object FullName, Length
    Write-Output "SHA-256: $hash"
} finally {
    $env:PATH = $oldPath
    $env:CARGO_HOME = $oldCargoHome
    Pop-Location
}
