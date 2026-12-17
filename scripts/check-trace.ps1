param([Parameter(Mandatory=$true)][string]$TaskFoot,
      [Parameter(Mandatory=$true)][string]$Probe,
      [Parameter(Mandatory=$true)][string]$Scratch,
      [ValidateRange(1,5)][int]$Rounds = 1)
$ErrorActionPreference = 'Stop'
function Confirm-TaskFootFixturePath([string]$Name) {
    if($Name -notmatch '^[A-Za-z]:[\\/]'){throw 'absolute local paths required'}
    $path = Get-Item -LiteralPath $Name -Force
    $parent = if ($path.PSIsContainer) { $path } else { $path.Directory }
    while($parent){
        if ($parent.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'unexpected link' }
        $parent=$parent.Parent
    }
    if($path.Attributes -band [IO.FileAttributes]::ReparsePoint) {throw 'unexpected link'}
    if ($path.FullName -ine [IO.Path]::GetFullPath($Name)) {throw 'unexpected path'}
}
foreach ($p in @($TaskFoot,$Probe,$Scratch)){Confirm-TaskFootFixturePath $p}
if(!(Test-Path -LiteralPath $Scratch -PathType Container)){throw 'use an existing test folder'}
$project = Split-Path -Parent $PSScriptRoot
$target = Join-Path $project 'target'
$Scratch = (Get-Item -LiteralPath $Scratch).FullName
if($Scratch -ine $target -and !$Scratch.StartsWith($target+'\',[StringComparison]::OrdinalIgnoreCase)){throw 'the test folder must be under target'}
foreach ($p in @($TaskFoot,$Probe)) {
    if (!(Test-Path -LiteralPath $p -PathType Leaf) -or [IO.Path]::GetExtension($p) -ine '.exe') {throw 'expected local, trusted .exe files'}
}
$lab = Join-Path $Scratch ('measurement-'+[guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $lab
Confirm-TaskFootFixturePath $lab
$log = @()
$snapshots = @()
$clock = [Diagnostics.Stopwatch]::StartNew()
function Start-TaskFootReference([string]$HomePath, [string]$Arguments) {
    $psi = [Diagnostics.ProcessStartInfo]::new()
    $psi.UseShellExecute=$false
    $psi.CreateNoWindow=$true
    $psi.FileName=$TaskFoot
    $psi.Arguments=$Arguments
    $psi.WorkingDirectory=$HomePath
    $psi.RedirectStandardOutput=$true
    $psi.RedirectStandardError=$true
    $psi.StandardOutputEncoding=$psi.StandardErrorEncoding=[Text.Encoding]::UTF8
    foreach($k in @('LOCALAPPDATA','TMP','TEMP','TF_LAB_ROOT')){$psi.EnvironmentVariables[$k]=$HomePath}
    $psi.EnvironmentVariables.Remove('TASKFOOT_RUN_ID')
    $psi.EnvironmentVariables.Remove('TASKFOOT_WORK_DIR')
    $psi.EnvironmentVariables['GIT_CEILING_DIRECTORIES']=$lab
    $psi.EnvironmentVariables['GIT_ALLOW_PROTOCOL']='file'
    return [Diagnostics.Process]::Start($psi)
}
function Read-TaskFootReference([string]$HomePath, [string]$Arguments) {
    $p=Start-TaskFootReference $HomePath $Arguments
    try{
        $err=$p.StandardError.ReadToEndAsync()
        $result=$p.StandardOutput.ReadToEnd()
        $p.WaitForExit()
        if($p.ExitCode -ne 0){throw "TaskFoot failed ($Arguments) $($err.Result)"}
        return $result | ConvertFrom-Json
    }finally{$p.Dispose()}
}
for($i=1;$i -le $Rounds;$i++){
    $tasks=@()
    foreach($mode in @('exit','release','stable','growth')){
        $base=Join-Path $lab "tf-lab-$i-$mode"
        $null=New-Item -ItemType Directory -Path $base
        Confirm-TaskFootFixturePath $base
        $wrapper=Start-TaskFootReference $base ('run --brief --watch 12 --label memory-lab -- "'+$Probe+'" '+$mode)
        $err=$wrapper.StandardError.ReadToEndAsync()
        $hello=$wrapper.StandardOutput.ReadLine()
        if($hello -notmatch '^([0-9]+) ([0-9a-f-]{36})$'){throw "No fixture handshake, $mode $($err.Result)"}
        $childId=[int]$Matches[1]
        $run=[guid]::Parse($Matches[2]).ToString()
        $child=[Diagnostics.Process]::GetProcessById($childId)
        $null=$child.Handle
        if($child.Path -ine $Probe -or $child.StartTime -lt $wrapper.StartTime){throw 'child mismatch'}
        $tasks+=@([pscustomobject]@{mode=$mode;root=$base;wrapper=$wrapper;child=$child;id=$run;errors=$err})
    }
    foreach($t in $tasks){
        if(!$t.wrapper.WaitForExit(30000) -or $t.wrapper.ExitCode -ne 0){throw "Run failed $($t.errors.Result)"}
        $t.wrapper.Dispose()
    }
    foreach($t in $tasks){
        if(!$t.child.WaitForExit(20000) -or !(Test-Path -LiteralPath (Join-Path $t.root 'done') -PathType Leaf)){throw 'fixture did not complete'}
        $childId=$t.child.Id
        $t.child.Dispose()
        $id=$t.id
        $report=Read-TaskFootReference $t.root "show $id --json"
        $proc=$report.process
        if($proc.coverage -ne 'job' -or $proc.exit_code -ne 0 -or $proc.observed_after_ms -lt 2000 -or $proc.remaining.Count -ne 1 -or $proc.remaining[0].pid -ne $childId){throw 'Job did not confirm this child at two seconds'}
        $audit=Read-TaskFootReference $t.root "audit $id --json"
        $tmp=Join-Path $t.root "TaskFoot\runs\$id\tmp"
        Confirm-TaskFootFixturePath $tmp
        $scan=Read-TaskFootReference $t.root ('scan --root "'+$tmp+'" --space --by-allocated --json')
        $mode=$t.mode
        $n=if($mode -eq 'exit'){1}else{5}
        $end=if($mode -eq 'growth'){16MB}else{8MB}
        if(!$report.scan.complete -or $report.scan.logical_bytes -ne 8MB -or $audit.temp.current_bytes -ne $end -or !$scan.complete -or $scan.logical_bytes -ne $end -or $scan.stats.allocation.unknown_files -ne 0){throw "Unexpected disk evidence for $mode"}
        $samples=@(Import-Csv -LiteralPath (Join-Path $t.root 'samples.csv'))
        if($samples.Count -ne $n){throw 'missing samples'}
        $observed=Read-TaskFootReference $t.root "trace $id --now --json"
        $expected=@{exit='insufficient';release='declined';stable='stable';growth='growing'}
        if (!$observed.complete -or $observed.summary.signals.Count -ne 1 -or $observed.summary.signals[0].trend -ne $expected[$mode] -or
            $observed.summary.last_process_count -ne 0 -or $observed.trace.points.Count -ne ($n+1) -or $observed.current.logical_bytes -ne $end) {
            throw 'unexpected summary'
        }
        $index=0
        $last=-1
        foreach ($sample in $samples){
            if([int]$sample.t_ms -le $last -or [long]$sample.private_bytes -le 0 -or [long]$sample.working_set_bytes -le 0){throw 'invalid observation'}
            $last=[int]$sample.t_ms
            $point=$observed.trace.points[$index++]
            $d=[math]::Abs([int]$point.offset_ms - $last)
            $private=[math]::Abs([long]$point.memory.private_bytes - [long]$sample.private_bytes)
            $ws=[math]::Abs([long]$point.memory.working_set_sum_bytes - [long]$sample.working_set_bytes)
            if(!$point.after_exit -or $d -gt 500 -or $point.memory.process_count -ne 1 -or $point.memory.processes[0].pid -ne $childId -or
                $point.disk.logical_bytes -ne [long]$sample.file_bytes -or $private -gt 1MB){throw 'unmatched sample'}
            $log+=@([pscustomobject]@{trial=$i;case=$mode;t_ms=$sample.t_ms;private_bytes=$sample.private_bytes;working_set_bytes=$sample.working_set_bytes;logical_bytes=$sample.file_bytes;offset_error_ms=$d;private_error_bytes=$private;working_set_error_bytes=$ws;logical_error_bytes=0})
        }
        $first=[long]$samples[0].private_bytes
        $final=[long]$samples[-1].private_bytes
        if($first -lt 16MB -or $first -gt 20MB -or ($mode -eq 'release' -and $final -gt 4MB) -or ($mode -eq 'stable' -and [math]::Abs($final-$first) -gt 1MB) -or ($mode -eq 'growth' -and $final-$first -lt 15MB)){throw 'unexpected memory result'}
        $snapshots+=@([pscustomobject]@{
            trial=$i;case=$mode;job_peak_bytes=$proc.peak_commit_bytes;observed_after_ms=$proc.observed_after_ms;remaining=$proc.remaining.Count
            initial_file_bytes=$report.scan.logical_bytes;final_file_bytes=$scan.logical_bytes;final_ntfs_bytes=$scan.stats.allocated_bytes
            initial_private_bytes=$first;private_10s_bytes=$(if($n -gt 1){$final}else{$null});exited=$true
        })
        $lastReading = if($n -gt 1){'{0:N2} MiB' -f ($final/1MB)}else{'exited before 4s'}
        Write-Output ("trial {0} {1} peak {2:N2} MiB, private {3:N2} MiB -> {4}, NTFS {5:N2} MiB, exited" -f $i,$mode,($proc.peak_commit_bytes/1MB),($first/1MB),$lastReading,($scan.stats.allocated_bytes/1MB))
    }
}
$log | Export-Csv -LiteralPath (Join-Path $lab 'samples.csv') -NoClobber -Encoding UTF8 -NoTypeInformation
$snapshots | Export-Csv -LiteralPath (Join-Path $lab 'verified.csv') -NoClobber -Encoding UTF8 -NoTypeInformation
Write-Output ("Matched {0} observations. Maximum absolute differences were {1} ms, {2} private bytes, {3} working set bytes, 0 logical bytes." -f $log.Count,
    ($log|Measure-Object -Property offset_error_ms -Maximum).Maximum,
    ($log|Measure-Object -Property private_error_bytes -Maximum).Maximum,
    ($log|Measure-Object -Property working_set_error_bytes -Maximum).Maximum)
Write-Output "Synthetic data retained for inspection at $lab"
