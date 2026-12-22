# Build with: cargo build --locked --features workbench-check --bin taskfoot-gui --example taskfoot_probe
# All input is synthetic. Screenshots and receipts remain under target for inspection.
[CmdletBinding()]
param(
    [ValidateSet('all','home','starter','live','balance','disk','history','vault','cart','review','perf','tray','worktrees','memory')]
    [string]$Suite = 'all',
    [switch]$Release,
    [switch]$KeepSamples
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
function New-TaskFootSpaceFixture([string]$Dir,[bool]$Cart,[bool]$Review = $false,[bool]$Balance = $false) {
    $files = @('build/cache/a.bundle:3190','build/maps/a.map:930','node_modules/pkg/module.js:2620',
        'artifacts/data.tar.gz:2050','preview/render.tmp:1180','outputs/review.png:948',
        'src/index.rs:398','logs/output.log:293','build.log:145','test.db:120','scratch.tmp:50')
    if ($Cart) { $files += @('locked.tmp:70','000007.log:6','state/CURRENT:2','state/MANIFEST-000004:3','state/session.log:7','main.py:3','__pycache__/main.cpython-313.pyc:30') }
    if ($Review) {
        $files = @('build-42/node_modules/lib-core/index.js:20992','build-42/package.json:1',
            'build-42/package-lock.json:1','build-42/node_modules/lib-core/package.json:1',
            'build-42/src/app.js:14','build-42/outputs/report.csv:100',
            'preview/node_modules/chart/index.js:12288','preview/node_modules/chart/package.json:1',
            'preview/package.json:1','preview/package-lock.json:1',
            'sandbox/node_modules/utils/index.js:1024','sandbox/package.json:1',
            'session.log:1024','export.tmp:768')
    }
    if ($Balance) {
        $files = @('Studio/motion/demo/node_modules/.cache/webpack/0.pack:4096',
            'Studio/motion/demo/node_modules/.vite/deps/demo.bin:2048',
            'Studio/runtime/engine.bin:16384','preview/cache/a.bin:12288',
            'review-185/copy.bin:1024','review-186/copy.bin:1024','DockerDesktopUpdates/initial.bin:3072',
            'build/output.bin:6144','logs/sample.log:1024')
    }
    foreach ($entry in $files) {
        $name,$n = $entry.Split(':')
        $path = Join-Path $Dir $name
        $parent = [IO.Path]::GetDirectoryName($path)
        $null = [IO.Directory]::CreateDirectory($parent)
        Assert-TaskFootTestPath $parent
        $stream = [IO.File]::Open($path,[IO.FileMode]::CreateNew)
        try {
            if ($Review -and $name.EndsWith('.json')) {
                $data = if ($name.EndsWith('package-lock.json')) { '{"lockfileVersion":3}' } else { '{"name":"sample","version":"1.0.0"}' }
                $payload = [Text.Encoding]::UTF8.GetBytes($data)
                $stream.Write($payload,0,$payload.Length)
            } else {
                $stream.SetLength([int64]$n * 1KB)
                $stream.Position = $stream.Length - 1
                $stream.WriteByte(1)
            }
        } finally { $stream.Dispose() }
        Get-Item -LiteralPath $path -Force | Select-Object FullName,Length,CreationTimeUtc,LastWriteTimeUtc,Attributes
    }
}
function Remove-TaskFootSpaceFixture([string]$Dir,[object[]]$Files) {
    # Only the exact inputs just created by this invocation. Leave any
    # changed input or unknown extra file alone. No recursive deletion.
    $prefix = [IO.Path]::GetFullPath($Dir).TrimEnd('\') + '\'
    $parents = @{}
    foreach ($file in $Files) {
        if (!$file.FullName.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase)) { throw 'Unexpected sample location' }
        Assert-TaskFootTestPath $file.FullName
        $item = Get-Item -LiteralPath $file.FullName -Force
        if ($item.PSIsContainer -or $item.Length -ne $file.Length -or $item.Attributes -ne $file.Attributes -or
            $item.CreationTimeUtc -ne $file.CreationTimeUtc -or $item.LastWriteTimeUtc -ne $file.LastWriteTimeUtc) {
            throw 'Test sample changed. Preserving it for inspection.'
        }
        $parent = $item.Directory
        while ($parent -and $parent.FullName.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase)) {
            $parents[$parent.FullName] = $true
            $parent = $parent.Parent
        }
    }
    foreach ($file in $Files) {
        Assert-TaskFootTestPath $file.FullName
        Remove-Item -LiteralPath $file.FullName
    }
    foreach ($p in ($parents.Keys | Sort-Object Length -Descending)) {
        Assert-TaskFootTestPath $p
        [IO.Directory]::Delete($p,$false)
    }
    Assert-TaskFootTestPath $Dir
    if (!(Get-ChildItem -LiteralPath $Dir -Force | Select-Object -First 1)) {
        [IO.Directory]::Delete($Dir,$false)
    } else {
        Write-Warning "Extra test data left untouched in $Dir"
    }
}
function New-TaskFootGitFixture([string]$Dir) {
    $git = @($env:ProgramW6432, $env:ProgramFiles, $env:LOCALAPPDATA) | Where-Object { $_ } | ForEach-Object {
        Join-Path $_ 'Git\cmd\git.exe'; Join-Path $_ 'Programs\Git\cmd\git.exe'
    } | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (!$git) { throw 'Git for Windows is required for worktrees suite.' }
    $repo = New-TaskFootTestDirectory $Dir 'repo'
    $run = {
        param([string]$At, [string[]]$GitArgs)
        # The only arguments are fixed Git tokens and paths relative to
        # the synthetic repo. An inherited GIT_DIR must never redirect it.
        if ($GitArgs -match '[^a-zA-Z0-9./_-]') { throw 'Unexpected fixture argument' }
        $info = [Diagnostics.ProcessStartInfo]::new()
        $info.FileName = $git
        $info.Arguments = $GitArgs -join ' '
        $info.WorkingDirectory = $At
        $info.UseShellExecute = $false
        $info.CreateNoWindow = $true
        $info.WindowStyle = [Diagnostics.ProcessWindowStyle]::Hidden
        foreach ($name in @($info.EnvironmentVariables.Keys)) {
            if ($name -like 'GIT_*') { $info.EnvironmentVariables.Remove($name) }
        }
        $info.EnvironmentVariables['GIT_CONFIG_NOSYSTEM'] = '1'
        $info.EnvironmentVariables['GIT_CONFIG_GLOBAL'] = 'NUL'
        $info.EnvironmentVariables['GIT_CEILING_DIRECTORIES'] = $Dir
        $info.EnvironmentVariables['GIT_TERMINAL_PROMPT'] = '0'
        foreach ($who in @('AUTHOR','COMMITTER')) {
            $info.EnvironmentVariables["GIT_${who}_NAME"] = 'TaskFoot Check'
            $info.EnvironmentVariables["GIT_${who}_EMAIL"] = 'check@taskfoot.local'
        }
        $p = [Diagnostics.Process]::Start($info)
        try {
            $p.WaitForExit()
            if ($p.ExitCode -ne 0) { throw "git failed: $($GitArgs -join ' ')" }
        } finally { $p.Dispose() }
    }
    & $run $repo @('init','-b','main')
    [IO.File]::WriteAllText((Join-Path $repo '.gitignore'), "target/`n")
    [IO.File]::WriteAllText((Join-Path $repo 'Cargo.toml'), "[package]`nname=`"demo`"`n")
    $null = [IO.Directory]::CreateDirectory((Join-Path $repo 'src'))
    [IO.File]::WriteAllText((Join-Path $repo 'src\main.rs'), "fn main() {}`n")
    & $run $repo @('add','.')
    & $run $repo @('commit','-m','initial')
    $null = [IO.Directory]::CreateDirectory((Join-Path $repo 'target\debug'))
    [IO.File]::WriteAllBytes((Join-Path $repo 'target\debug\main.bin'), (New-Object byte[] 262144))
    $merged = Join-Path $Dir 'wt-merged'
    & $run $repo @('worktree','add','-b','feat/merged','../wt-merged')
    $null = [IO.Directory]::CreateDirectory((Join-Path $merged 'target\debug'))
    [IO.File]::WriteAllBytes((Join-Path $merged 'target\debug\sub.bin'), (New-Object byte[] 524288))
    $dirty = Join-Path $Dir 'wt-dirty'
    & $run $repo @('worktree','add','-b','feat/wip','../wt-dirty')
    [IO.File]::WriteAllText((Join-Path $dirty 'notes.txt'), 'uncommitted draft')
    & $run $repo @('branch','chore/old-merged','HEAD')
    return $repo
}
function Invoke-TaskFootVisualTest([string]$Case) {
    $name = 'ui-check-' + [guid]::NewGuid().ToString('N')
    $cwd = New-TaskFootTestDirectory $target $name
    $state = New-TaskFootTestDirectory $cwd 'state'
    $temp = New-TaskFootTestDirectory $cwd 'scratch'
    if ($Case -eq 'starter') { $null = New-TaskFootTestDirectory $cwd 'demo-project' }
    Write-Host "$Case output: $cwd"
    $lock = $null
    $job = $null
    $exited = $false
    $probeCopy = $null
    if ($Case -in @('history','vault')) {
        $probeCopy = Join-Path $cwd 'sample probe.exe'
        [IO.File]::Copy($probe,$probeCopy,$false)
        Assert-TaskFootTestPath $probeCopy
        $probeHash = (Get-FileHash -LiteralPath $probeCopy -Algorithm SHA256).Hash
        $probeBorn = (Get-Item -LiteralPath $probeCopy -Force).CreationTimeUtc
    }
    if ($Case -eq 'cart') {
        # A Git checkout must not be eligible. Create a separate unique sandbox
        # for this test only. Never pass the system temporary root to a scan.
        $temp = New-TaskFootTestDirectory ([IO.Path]::GetTempPath().TrimEnd('\')) ('taskfoot-cart-' + $name)
        Write-Host "Selection sample: $temp"
    }
    $inputs = @()
    if ($Case -eq 'review') {
        # A real same-volume round trip must be outside the checkout. Create a
        # unique peer only; never scan its parent or reuse a previous fixture.
        $temp = New-TaskFootTestDirectory ([IO.Directory]::GetParent($root).FullName) ('taskfoot-review-' + $name)
        Write-Host "Review sample: $temp"
        $inputs = @(New-TaskFootSpaceFixture $temp $false $true)
    }
    $gitTarget = $null
    if ($Case -in @('home','history','disk','cart','memory','balance')) { $inputs = @(New-TaskFootSpaceFixture $temp ($Case -eq 'cart') $false ($Case -eq 'balance')) }
    if ($Case -eq 'worktrees') { $gitTarget = New-TaskFootGitFixture $temp }
    try {
        if ($Case -eq 'cart') {
            $lock = [IO.File]::Open((Join-Path $temp 'locked.tmp'),[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::None)
        }
        if ($Case -eq 'review') {
            $lock = [IO.File]::Open((Join-Path $temp 'preview\node_modules\chart\index.js'),[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::None)
        }
        $info = [Diagnostics.ProcessStartInfo]::new()
        $info.FileName = $gui
        $info.Arguments = "--check-ui $Case"
        if ($KeepSamples) { $info.Arguments += ' --keep' }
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
        $info.EnvironmentVariables['TEMP'] = if ($gitTarget) { $gitTarget } else { $temp }
        $info.EnvironmentVariables['TMP'] = if ($gitTarget) { $gitTarget } else { $temp }
        $job = [Diagnostics.Process]::Start($info)
        # The UI deadline is unchanged. Its outer controller additionally
        # waits for the test job to drain before releasing the profile.
        if (!$job.WaitForExit(123000)) {
            $null = $job.CloseMainWindow()
            throw 'The test window did not finish.'
        }
        $exited = $true
        $result = Join-Path $cwd 'check.json'
        if ($job.ExitCode -ne 0 -and ![IO.File]::Exists($result)) {
            throw "Exit $($job.ExitCode). Rebuild the test binary with workbench-check."
        }
        Assert-TaskFootTestPath $result
        $report = Get-Content -LiteralPath $result -Encoding UTF8 -Raw | ConvertFrom-Json
        if ($report.failure -or $report.errors.Count -or !$report.checks.Count) {
            throw ($report | ConvertTo-Json -Depth 6)
        }
        if ($job.ExitCode -ne 0) {
            # The page can finish successfully before the host reports a
            # runtime failure. Only count file names in this test profile.
            $reports = Join-Path $state 'TaskFoot\WebView\EBWebView\Crashpad\reports'
            if ([IO.Directory]::Exists($reports)) {
                Assert-TaskFootTestPath $reports
                $count = @(Get-ChildItem -LiteralPath $reports -File -Filter '*.dmp' -Force).Count
                if ($count) {
                    throw "$Case failed with $count WebView2 crash report(s). Keep dumps private. Exit $($job.ExitCode)."
                }
            }
            throw "Exit $($job.ExitCode). Check the test WebView profile."
        }
        if ($Case -eq 'cart') {
            foreach ($item in @('scratch.tmp','logs\output.log','build.log','test.db','locked.tmp')) {
                Assert-TaskFootTestPath (Join-Path $temp $item)
            }
        }
        if ($report.frames) { Write-Host ($report.frames | ConvertTo-Json -Compress) }
        if ($report.memory) { Write-Host ($report.memory | ConvertTo-Json -Depth 5 -Compress) }
        Write-Host "$Case passed $($report.checks.Count) checks"
    } finally {
        if ($lock) { $lock.Dispose() }
        if ($job) { $job.Dispose() }
        # A failed UI assertion still leaves a receipt and screenshots.
        # Remove only unchanged inputs created here, after the process exits.
        # A partial move, timeout or unknown extra entry must be preserved.
        if ($Case -eq 'review' -and $exited -and !$KeepSamples -and $inputs.Count) {
            try {
                Remove-TaskFootSpaceFixture $temp $inputs
                $inputs = @()
            } catch {
                if (!$report -or $report.failure -or $report.errors.Count) {
                    Write-Warning 'Review sample changed or could not be verified. Preserving it for inspection.'
                } else { throw }
            }
        }
    }
    if (!$KeepSamples -and $inputs.Count) { Remove-TaskFootSpaceFixture $temp $inputs }
    if (!$KeepSamples -and $probeCopy) {
        Assert-TaskFootTestPath $probeCopy
        if ((Get-Item -LiteralPath $probeCopy -Force).CreationTimeUtc -ne $probeBorn -or
            (Get-FileHash -LiteralPath $probeCopy -Algorithm SHA256).Hash -cne $probeHash) {
            throw 'The probe changed. Preserving the test folder.'
        }
        [IO.File]::Delete($probeCopy)
    }
}

Assert-TaskFootTestPath $gui
Assert-TaskFootTestPath $probe
$cases = if ($Suite -eq 'all') { @('home','starter','live','balance','disk','history','vault','cart','review','perf','tray','worktrees','memory') } else { @($Suite) }
foreach ($case in $cases) { Invoke-TaskFootVisualTest $case }
Write-Host 'Screenshots and receipts kept in the test folders printed above. This check never commits a move to the system Recycle Bin.'
