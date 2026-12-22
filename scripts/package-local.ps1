# Produce a new, unsigned portable archive from an offline Windows x64 build.
# No publication, signing, plugin installation, or in-place upgrade.
[CmdletBinding()]
param([string]$Toolchain, [switch]$Verify, [switch]$SoftwareTest)
$ErrorActionPreference = 'Stop'
$root = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$target = Join-Path $root 'target'
$utf8 = [Text.UTF8Encoding]::new($false)
if ((Test-Path -LiteralPath $target) -and ((Get-Item -LiteralPath $target -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Use a local, non-redirected target directory.'
}
& "$PSScriptRoot\build-local.ps1" -Toolchain $Toolchain -Verify:$Verify -SoftwareTest:$SoftwareTest
$release = Join-Path $target 'release'
$about = & "$release\taskfoot.exe" --version
if ($LASTEXITCODE -or $about -cnotmatch '^TaskFoot ([0-9]+\.[0-9]+)$') { throw 'Unknown version.' }
$version = $Matches[1]
$variant = if ($SoftwareTest) { '-software-test' } else { '' }
$name = "TaskFoot-v${version}${variant}-windows-x64"
$package = Join-Path $target $name
$zip = "$package.zip"
foreach ($entry in $package, $zip, "$zip.sha256") {
    if (Test-Path -LiteralPath $entry) { throw "Already exists, keeping $entry" }
}
$work = Join-Path $target "pack-$([Guid]::NewGuid())"
foreach ($entry in $work, $package, "$package\docs", "$package\fixtures", "$package\fixtures\trace") {
    $null = New-Item -ItemType Directory -Path $entry
}
$contents = [Collections.Generic.List[string]]::new()
function Copy-TaskFootPackageFile([string]$From, [string]$Relative) {
    $source = Get-Item -LiteralPath $From -Force
    if ($source.PSIsContainer -or ($source.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Expected a file.' }
    [IO.File]::Copy($source.FullName, (Join-Path $package $Relative), $false)
    $contents.Add($Relative)
}
foreach ($file in 'taskfoot.exe','taskfoot-gui.exe','examples\demo.exe','examples\bench_desktop.exe','examples\taskfoot_probe.exe') {
    Copy-TaskFootPackageFile "$release\$file" ([IO.Path]::GetFileName($file))
}
$docs = @("v$version.md", 'workbench-guard.png', 'v0.354.md', 'workbench-daily.png', 'connections.md', 'v0.353.md', 'workbench-cache-growth.png', 'v0.352.md', 'workbench-balance.png', 'v0.351.md', 'v0.350.md', 'v0.349.md',
    'workbench-review.png', 'workbench-review-list.png', 'workbench-dependency.png', 'workbench-in-use.png',
    'v0.348.md', 'v0.347.md', 'memory-v0.347.csv', 'memory-v0.347.svg',
    'v0.346.md', 'v0.345.md', 'v0.344.md', 'v0.343.md', 'v0.342.md', 'v0.341.md', 'v0.340.md',
    'workbench-welcome.png', 'workbench-guide.png', 'workbench-tour.png', 'workbench-session.png', 'workbench-cache.png',
    'workbench-home.png','workbench-help.png','workbench-start.png','workbench-sample-bill.png',
    'workbench-history.png','workbench-disk.png','workbench-overview.png','workbench-sun.png',
    'workbench-timeline.png','workbench-compact.png','workbench-search.png','workbench-live.png')
foreach ($doc in $docs | Select-Object -Unique) {
    Copy-TaskFootPackageFile "$root\docs\$doc" "docs/$doc"
}
foreach ($file in 'growth.json','samples.csv','self_probe.rs') {
    Copy-TaskFootPackageFile "$root\fixtures\trace\$file" "fixtures/trace/$file"
}
$guide = [IO.File]::ReadAllText("$root\docs\portable.txt").Replace('@VERSION@', $version).Replace('@VARIANT@', $variant)
if (!$guide.Contains("TaskFoot v$version$variant ") -or !$guide.Contains("docs/v$version.md") -or
    $guide -match '@[A-Z_]+@') { throw 'Unexpected portable guide version or document reference.' }
[IO.File]::WriteAllText("$package\README.txt", $guide, [Text.UTF8Encoding]::new($true))
$contents.Add('README.txt')
$staging = @{}
$created = (Get-Item -LiteralPath $work -Force).CreationTimeUtc
Push-Location -LiteralPath $work
try {
    foreach ($action in 'scan','review') {
        & "$package\demo.exe" $action
        if ($LASTEXITCODE) { throw "Failed to generate $action example." }
        $page = @(Get-ChildItem -LiteralPath $work -File -Filter "taskfoot-$action-*.html")
        if ($page.Count -ne 1) { throw 'Unexpected number of reports.' }
        $html = [IO.File]::ReadAllText($page[0].FullName)
        if ($html -match '(?i)\b[a-z]:[\\/]|file://|taskfoot-demo-[a-f0-9-]{36}') { throw 'Unexpected local path in sample.' }
        Copy-TaskFootPackageFile $page[0].FullName "$action-example.html"
        $staging[$action] = $page[0].FullName
    }
} finally {
    Pop-Location
}
$checks = foreach ($file in $contents | Sort-Object) {
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath "$package\$file").Hash
    "$hash  $file"
}
[IO.File]::WriteAllLines("$package\SHA256SUMS.txt", [string[]]$checks, $utf8)
$contents.Add('SHA256SUMS.txt')
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [IO.Compression.ZipFile]::Open($zip, [IO.Compression.ZipArchiveMode]::Create)
try {
    foreach ($file in $contents) {
        $null = [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, "$package\$file", $file)
    }
} finally { $archive.Dispose() }
$checksum = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash
[IO.File]::WriteAllText("$zip.sha256", "$checksum  $name.zip" + [Environment]::NewLine, $utf8)
# Only the two just-generated HTML copies, after the verified archive exists.
$stage = Get-Item -LiteralPath $work -Force
if ($stage.CreationTimeUtc -ne $created -or $stage.Parent.FullName -cne $target -or
    ($stage.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
    ((Get-Item -LiteralPath $target -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Staging directory changed. Keeping the files.'
}
foreach ($action in 'scan','review') {
    $source = Get-Item -LiteralPath $staging[$action] -Force
    if ($source.PSIsContainer -or $source.Directory.FullName -cne $work -or
        $source.Name -cnotmatch "^taskfoot-$action-[a-f0-9-]{36}\.html$" -or
        ($source.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        (Get-FileHash -LiteralPath $source.FullName -Algorithm SHA256).Hash -cne
            (Get-FileHash -LiteralPath (Join-Path $package "$action-example.html") -Algorithm SHA256).Hash) {
        throw 'Unexpected staging file. Keeping it for inspection.'
    }
    [IO.File]::Delete($source.FullName)
}
[IO.Directory]::Delete($work,$false)
Write-Host "Unsigned archive $zip"
Write-Host "SHA256 $checksum"
