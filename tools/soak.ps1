# Offline lab. Explicit render endpoint selection only, no playback or recording.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string[]]$Loopback,
    [ValidateRange(10,86400)][int]$Seconds=3600,
    [ValidateRange(2,120)][int]$Interval=30,
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_-]+$')][string]$Case
)
$ErrorActionPreference='Stop'
$root=Resolve-Path -LiteralPath "$PSScriptRoot/.."
$folder="$root/measurements/$Case"
if (Test-Path -LiteralPath $folder) {throw 'Use a unique case ID'}
if ($Loopback.Count -eq 0 -or ($Loopback | Where-Object { $_.Contains('"') -or $_.Contains([char]0) })){throw 'Use an exact endpoint ID'}
New-Item -ItemType Directory -Path $folder | Out-Null
$bin=(Get-Item "$root/target/release/rustmixer-engine.exe").FullName
$argv=@('--seconds',$Seconds,'--analyze')
$gain=[math]::Floor(1000/$Loopback.Count)
foreach($endpoint in $Loopback){ $argv+=@('--loopback',('"'+$endpoint+'"'),$gain) }
$start=[Diagnostics.Stopwatch]::StartNew()
$process=Start-Process $bin -ArgumentList $argv -RedirectStandardOutput "$folder/final.txt" -NoNewWindow -PassThru
$count=0
$previous=0L
$stalled=0
$failed=0
while (!$process.WaitForExit(1000*$Interval)) {
    $status = & $bin status $process.Id | Out-String
    if($LASTEXITCODE -ne 0 -or $status -notmatch 'frames=(\d+) .*xruns=(\d+) discontinuities=(\d+)'){
        if(!$process.HasExited){$failed++}
        continue
    }
    $frames=[long]$Matches[1]
    $process.Refresh()
    if($frames -le $previous){$stalled++}
    $point=[pscustomobject]@{
        Sample=++$count
        Time=[math]::Round($start.Elapsed.TotalSeconds,2)
        Frames=$frames
        Xruns=$Matches[2]
        Gaps=$Matches[3]
        CpuSeconds=$process.CPU
        PrivateBytes=$process.PrivateMemorySize64
        WS=$process.WorkingSet64
        Handles=$process.HandleCount
    }
    $point | Export-Csv -LiteralPath "$folder/progress.csv" -Append
    if ($count%10 -eq 0 -or $frames -le $previous){Write-Host "sample=$count frames=$frames xruns=$($point.Xruns) gaps=$($point.Gaps)"}
    $previous=$frames
}
$final=Get-Content -LiteralPath "$folder/final.txt"
$final
"polls=$count ipc_failures=$failed stalled=$stalled"
if ($process.ExitCode -ne 0 -or $failed -or $stalled -or !$count -or $final[0] -notmatch 'xruns=0 discontinuities=0' -or $final[1] -notmatch 'timeouts: 0,'){throw "Investigate the run before accepting results"}
