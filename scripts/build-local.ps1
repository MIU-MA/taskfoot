# Build unsigned local distribution binaries without embedding the developer's
# Cargo registry path. No persistent config changes. Requires Windows x64 MSVC.
[CmdletBinding(DefaultParameterSetName='Package')]
param(
    [Parameter(ParameterSetName='Package')][switch]$Verify,
    [Parameter(ParameterSetName='Package')][switch]$SoftwareTest,
    [Parameter(ParameterSetName='Check', Mandatory)][switch]$Check,
    [Parameter(ParameterSetName='BenchWorkflow', Mandatory)][switch]$BenchWorkflow,
    [Parameter(ParameterSetName='BenchHooks', Mandatory)][switch]$BenchHooks,
    [Parameter(ParameterSetName='BenchPrevention', Mandatory)][switch]$BenchPrevention,
    [string]$Toolchain
)

$ErrorActionPreference = 'Stop'
$repository = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$saved = @{}

function Set-TaskFootProcessVariable {
    param([string]$Name, [string]$Value)
    if (!$saved.ContainsKey($Name)) {
        $saved[$Name] = [Environment]::GetEnvironmentVariable($Name, 'Process')
    }
    [Environment]::SetEnvironmentVariable($Name, $Value, 'Process')
}

function Get-TaskFootToolchain {
    # Do not use rustup which, cargo on PATH or any installer to discover tools.
    $homeDir = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE '.rustup' }
    $location = if ($Toolchain) {
        $Toolchain
    } elseif ($env:RUSTUP_TOOLCHAIN -match '^[A-Za-z]:[\\/]') {
        $env:RUSTUP_TOOLCHAIN
    } else {
        $name = if ($env:RUSTUP_TOOLCHAIN) { $env:RUSTUP_TOOLCHAIN } else { 'stable-x86_64-pc-windows-msvc' }
        if ($name -notmatch '^[a-zA-Z0-9._-]+-x86_64-pc-windows-msvc$') {
            throw 'Specify -Toolchain with the absolute path of an installed Windows x64 MSVC toolchain.'
        }
        Join-Path $homeDir "toolchains\$name"
    }
    if ($location -notmatch '^[A-Za-z]:[\\/]' -or !(Test-Path -LiteralPath "$location\lib\rustlib\x86_64-pc-windows-msvc\lib" -PathType Container) -or
        (Test-Path -LiteralPath "$location\bin\rustup.exe")) {
        throw 'An installed local Windows x64 MSVC toolchain is required. Nothing will be installed.'
    }
    $root = (Get-Item -LiteralPath $location -Force).FullName
    $tools = @('cargo', 'rustc', 'rustdoc')
    if ($Check -or $Verify) { $tools += @('rustfmt', 'cargo-fmt', 'cargo-clippy', 'clippy-driver') }
    foreach ($tool in $tools) {
        $entry = Get-Item -LiteralPath "$root\bin\$tool.exe" -Force -ErrorAction SilentlyContinue
        if (!$entry -or $entry.PSIsContainer -or !$entry.Length -or ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Missing local tool $tool. Not installing or updating components."
        }
    }
    return $root
}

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
    $root = Get-TaskFootToolchain
    $bin = Join-Path $root 'bin'
    $cargo = Join-Path $bin 'cargo.exe'
    $paths = $env:PATH -split ';' | Where-Object {
        $_ -and $_ -ne $bin -and $_ -ne "$cargoRoot\bin" -and $_ -notmatch '\\\.cargo\\bin\\?$'
    }
    $vars = @{
        PATH = (@($bin) + @($paths)) -join ';'
        CARGO = $cargo
        RUSTC = "$bin\rustc.exe"
        RUSTDOC = "$bin\rustdoc.exe"
        RUSTFMT = "$bin\rustfmt.exe"
        CARGO_NET_OFFLINE = 'true'
        RUSTUP_AUTO_INSTALL = '0'
        RUSTUP_TOOLCHAIN = $root
        RUSTUP_HOME = Join-Path $repository "target\no-rustup-$([Guid]::NewGuid())"
        RUSTUP_DIST_SERVER = 'file:///taskfoot-no-distribution'
        RUSTUP_UPDATE_ROOT = 'file:///taskfoot-no-update'
        RUSTC_WRAPPER = ''
        RUSTC_WORKSPACE_WRAPPER = ''
    }
    foreach ($key in $vars.Keys) { Set-TaskFootProcessVariable $key $vars[$key] }
    if ($Check) {
        & $cargo run --locked --offline --release --target-dir target --example check_local
        if ($LASTEXITCODE) { throw 'Local regression failed' }
        return
    }
    if ($BenchWorkflow) {
        & $cargo build --locked --offline --release --target-dir target --bin taskfoot
        if ($LASTEXITCODE) { throw 'Failed to build taskfoot' }
        & $cargo run --locked --offline --release --target-dir target --example bench_workflow
        if ($LASTEXITCODE) { throw 'Workflow benchmark failed' }
        return
    }
    # Encoded flags override .cargo/config.toml, so keep its static runtime.
    # rustc applies the last matching remap first.
    $flags = @(
        '-Ctarget-feature=+crt-static'
        "--remap-path-prefix=$env:USERPROFILE=/local"
        "--remap-path-prefix=$cargoRoot=/cargo"
        "--remap-path-prefix=$repository=."
    ) -join [char]31
    Set-TaskFootProcessVariable CARGO_ENCODED_RUSTFLAGS $flags
    if ($BenchPrevention) {
        & $cargo build --locked --offline --release --target-dir target --bin taskfoot
        if ($LASTEXITCODE) { throw 'Failed to build taskfoot' }
        & $cargo run --locked --offline --release --target-dir target --example bench_workflow -- --prevention
        if ($LASTEXITCODE) { throw 'Prevention benchmark failed' }
        return
    }
    if ($BenchHooks) {
        & $cargo build --locked --offline --release --target-dir target --bin taskfoot --example bench_hooks
        if ($LASTEXITCODE) { throw 'Failed to build the hook benchmark' }
        & .\target\release\examples\bench_hooks.exe
        if ($LASTEXITCODE) { throw 'Hook benchmark failed' }
        return
    }
    $renderOptions = @()
    if ($SoftwareTest) {
        Write-Host 'Local software rendering diagnostic build. Runtime support may vary.'
        $renderOptions = @('--features','software-render-test')
    }
    & $cargo build --locked --offline --release --target-dir target --bin taskfoot --bin taskfoot-gui --example demo --example bench_desktop --example taskfoot_probe @renderOptions
    if ($LASTEXITCODE) { throw 'Failed to build CLI, desktop, demo and benchmark' }
    if ($Verify) {
        & $cargo test --locked --offline --release --target-dir target --all-targets @renderOptions
        if ($LASTEXITCODE) { throw 'Release regression failed' }
    }
    foreach ($relative in 'target\release\taskfoot.exe', 'target\release\taskfoot-gui.exe', 'target\release\examples\demo.exe', 'target\release\examples\bench_desktop.exe', 'target\release\examples\taskfoot_probe.exe') {
        Assert-TaskFootBinaryPaths (Join-Path $repository $relative) @($env:USERPROFILE, $cargoRoot, $repository)
    }
} finally {
    foreach ($key in $saved.Keys) {
        [Environment]::SetEnvironmentVariable($key, $saved[$key], 'Process')
    }
    Pop-Location
}
