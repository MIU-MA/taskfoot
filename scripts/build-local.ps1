# Build unsigned local distribution binaries without embedding the developer's
# Cargo registry path. No persistent config changes. Requires Windows x64 MSVC.
[CmdletBinding()]
param([switch]$Verify)

$ErrorActionPreference = 'Stop'
$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
$repository = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName

function Assert-TaskFootBinaryPaths {
    param([string]$FileName, [string[]]$Prefixes)
    $binary = [System.IO.File]::ReadAllBytes($FileName)
    $utf8 = [Text.Encoding]::UTF8.GetString($binary)
    $wide = [Text.Encoding]::Unicode.GetString($binary)
    $wideOdd = [Text.Encoding]::Unicode.GetString($binary, 1, $binary.Length - 1)
    foreach ($path in $Prefixes) {
        foreach ($prefix in @($path, $path.Replace('\', '/'))) {
            foreach ($text in @($utf8, $wide, $wideOdd)) {
                if ($text.IndexOf($prefix, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
                    throw "Local build path found in $([IO.Path]::GetFileName($FileName))"
                }
            }
        }
    }
    Get-FileHash -Algorithm SHA256 -LiteralPath $FileName
}

Push-Location -LiteralPath $repository
try {
    if (-not $env:USERPROFILE) { throw 'USERPROFILE is required' }
    $cargoRoot = if ($env:CARGO_HOME) {
        $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($env:CARGO_HOME)
    } else {
        Join-Path $env:USERPROFILE '.cargo'
    }
    # Encoded flags override .cargo/config.toml, so keep its static runtime.
    # rustc applies the last matching remap first.
    $env:CARGO_ENCODED_RUSTFLAGS = @(
        '-Ctarget-feature=+crt-static'
        "--remap-path-prefix=$env:USERPROFILE=/local"
        "--remap-path-prefix=$cargoRoot=/cargo"
        "--remap-path-prefix=$repository=."
    ) -join [char]31
    cargo build --locked --release --target-dir target --bin taskfoot --example demo
    if ($LASTEXITCODE) { throw 'Failed to build taskfoot and demo' }
    if ($Verify) {
        cargo test --locked --release --target-dir target --all-targets
        if ($LASTEXITCODE) { throw 'Release regression failed' }
    }
    foreach ($relative in 'target\release\taskfoot.exe', 'target\release\examples\demo.exe') {
        Assert-TaskFootBinaryPaths (Join-Path $repository $relative) @($env:USERPROFILE, $cargoRoot, $repository)
    }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
    Pop-Location
}
