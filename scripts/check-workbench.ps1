# Build with: cargo build --locked --features workbench-check --bin taskfoot-gui --example taskfoot_probe
# All input is synthetic. Screenshots and receipts remain under target for inspection.
[CmdletBinding()]
param(
    [ValidateSet('all','live','disk','history','vault','cart','perf')]
    [string]$Suite = 'all',
    [switch]$Release
)
$ErrorActionPreference = 'Stop'
$root = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$target = Join-Path $root 'target'
$profile = if ($Release) { 'release' } else { 'debug' }
$gui = Join-Path $target "$profile\taskfoot-gui.exe"
$probe = Join-Path $target "$profile\examples\taskfoot_probe.exe"

function Assert-TaskFootTestPath([string]$Path) {
    if ($Path -notmatch '^[A-Za-z]:[\\/]') { throw 'A local path is required.' }
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.FullName -ine [IO.Path]::GetFullPath($Path)) { throw 'Unexpected path' }
    while ($item) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected link' }
        $item = if ($item.PSIsContainer) { $item.Parent } else { $item.Directory }
    }
}
function New-TaskFootTestDirectory([string]$Parent,[string]$Leaf) {
    Assert-TaskFootTestPath $Parent
    $dir = Join-Path $Parent $Leaf
    $null = New-Item -ItemType Directory -Path $dir
    Assert-TaskFootTestPath $dir
    return $dir
}
function New-TaskFootSpaceFixture([string]$Dir,[bool]$Cart) {
    $files = @('build/cache/a.bundle:3190','build/maps/a.map:930','node_modules/pkg/module.js:2620',
        'artifacts/data.tar.gz:2050','preview/render.tmp:1180','outputs/review.png:948',
        'src/index.rs:398','logs/output.log:293','build.log:145','test.db:120','scratch.tmp:50')
    if ($Cart) { $files += @('locked.tmp:70','main.py:3','__pycache__/main.cpython-313.pyc:30') }
    foreach ($entry in $files) {
        $name,$n = $entry.Split(':')
        $path = Join-Path $Dir $name
        $parent = [IO.Path]::GetDirectoryName($path)
        $null = [IO.Directory]::CreateDirectory($parent)
        Assert-TaskFootTestPath $parent
        $stream = [IO.File]::Open($path,[IO.FileMode]::CreateNew)
        try {
            $stream.SetLength([int64]$n * 1KB)
            $stream.Position = $stream.Length - 1
            $stream.WriteByte(1)
        } finally { $stream.Dispose() }
    }
}
function Invoke-TaskFootVisualTest([string]$Case) {
    $name = 'ui-check-' + [guid]::NewGuid().ToString('N')
    $cwd = New-TaskFootTestDirectory $target $name
    $state = New-TaskFootTestDirectory $cwd 'state'
    $temp = New-TaskFootTestDirectory $cwd 'scratch'
    Write-Host "$Case output: $cwd"
    $lock = $null
    $job = $null
    if ($Case -in @('history','vault')) {
        Copy-Item -LiteralPath $probe -Destination (Join-Path $cwd 'sample probe.exe')
    }
    if ($Case -eq 'cart') {
        # A Git checkout must not be eligible. Create a separate unique sandbox
        # for this test only. Never pass the system temporary root to a scan.
        $temp = New-TaskFootTestDirectory ([IO.Path]::GetTempPath().TrimEnd('\')) ('taskfoot-cart-' + $name)
        Write-Host "Selection sample retained for inspection: $temp"
    }
    if ($Case -in @('history','disk','cart')) { New-TaskFootSpaceFixture $temp ($Case -eq 'cart') }
    try {
        if ($Case -eq 'cart') {
            $lock = [IO.File]::Open((Join-Path $temp 'locked.tmp'),[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::None)
        }
        $info = [Diagnostics.ProcessStartInfo]::new()
        $info.FileName = $gui
        $info.Arguments = "--check-ui $Case"
        $info.WorkingDirectory = $cwd
        $info.UseShellExecute = $false
        $info.CreateNoWindow = $true
        $info.WindowStyle = [Diagnostics.ProcessWindowStyle]::Hidden
        foreach ($key in @('TASKFOOT_RUN_ID','TASKFOOT_WORK_DIR','WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS')) {
            $info.EnvironmentVariables.Remove($key)
        }
        $info.EnvironmentVariables['GIT_CEILING_DIRECTORIES'] = $cwd
        $info.EnvironmentVariables['WEBVIEW2_USER_DATA_FOLDER'] = Join-Path $state 'TaskFoot\WebView'
        $info.EnvironmentVariables['LOCALAPPDATA'] = $state
        $info.EnvironmentVariables['TEMP'] = $temp
        $info.EnvironmentVariables['TMP'] = $temp
        $job = [Diagnostics.Process]::Start($info)
        if (!$job.WaitForExit(85000)) {
            $null = $job.CloseMainWindow()
            throw 'The test window did not finish.'
        }
        if ($job.ExitCode -ne 0) { throw "Exit $($job.ExitCode). Rebuild the test binary with workbench-check." }
        $result = Join-Path $cwd 'check.json'
        Assert-TaskFootTestPath $result
        $report = Get-Content -LiteralPath $result -Encoding UTF8 -Raw | ConvertFrom-Json
        if ($report.failure -or $report.errors.Count -or !$report.checks.Count) {
            throw ($report | ConvertTo-Json -Depth 6)
        }
        if ($Case -eq 'cart') {
            foreach ($item in @('scratch.tmp','logs\output.log','build.log','test.db','locked.tmp')) {
                Assert-TaskFootTestPath (Join-Path $temp $item)
            }
        }
        if ($report.frames) { Write-Host ($report.frames | ConvertTo-Json -Compress) }
        Write-Host "$Case passed $($report.checks.Count) checks"
    } finally {
        if ($lock) { $lock.Dispose() }
        if ($job) { $job.Dispose() }
    }
}

Assert-TaskFootTestPath $gui
Assert-TaskFootTestPath $probe
$cases = if ($Suite -eq 'all') { @('history','vault','cart','perf') } else { @($Suite) }
foreach ($case in $cases) { Invoke-TaskFootVisualTest $case }
Write-Host 'Results kept in the unique test folders printed above. This check never commits a move to the system Recycle Bin.'
