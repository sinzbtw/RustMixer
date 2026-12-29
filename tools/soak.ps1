# Offline lab. Explicit render endpoint selection only, no playback or recording.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string[]]$Loopback,
    [ValidateRange(10,259200)][int]$Seconds=3600,
    [ValidateRange(2,120)][int]$Interval=30,
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_-]+$')][string]$Case,
    [switch]$ObserveClocks,
    [switch]$SyncClocks
)
$ErrorActionPreference='Stop'
$root=Resolve-Path -LiteralPath "$PSScriptRoot/.."
$folder="$root/measurements/$Case"
if (Test-Path -LiteralPath $folder) {throw 'Use a unique case ID'}
if ($Interval -ge $Seconds) {throw 'Poll interval must be shorter than the run'}
if($SyncClocks -and $Loopback.Count -lt 2){throw 'Choose at least two independent sources for clock tracking'}
if(($SyncClocks -or $ObserveClocks) -and $Interval -gt 60){throw 'Clock sample interval must be 60 seconds or less'}
if ($Loopback.Count -eq 0 -or ($Loopback | Where-Object { !$_.Trim() -or $_.StartsWith('-') -or $_.Contains('"') -or $_.Contains([char]0) })){throw 'Use an exact endpoint ID'}
New-Item -ItemType Directory -Path $folder | Out-Null
# Pin both the service and status clients to the same build for this run.
$bin="$folder/rustmixer-engine.exe"
Copy-Item -LiteralPath "$root/target/release/rustmixer-engine.exe" -Destination $bin
(Get-FileHash -LiteralPath $bin -Algorithm SHA256).Hash | Set-Content "$folder/build.sha256"
$argv=@('--seconds',$Seconds,'--analyze')
if($SyncClocks){ $argv+='--sync-clocks' }
$gain=[math]::Floor(1000/$Loopback.Count)
foreach($endpoint in $Loopback){ $argv+=@('--loopback',('"'+$endpoint+'"'),$gain) }
$start=[Diagnostics.Stopwatch]::StartNew()
$process=Start-Process $bin -ArgumentList $argv -RedirectStandardOutput "$folder/final.txt" -NoNewWindow -PassThru
$count=0
$previous=0L
$stalled=0
$failed=0
$badClocks=0
$lockedLanes=@{}
try {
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
        if($ObserveClocks -or $SyncClocks){
            for($lane=0;$lane -lt $Loopback.Length;$lane++){
                $line=& $bin clock $process.Id $lane
                if ($LASTEXITCODE -or $line -eq 'clock busy'){
                    if(!$process.HasExited){$badClocks++}
                    continue
                }
                $role=if(!$SyncClocks){'fixed'}elseif(!$lane){'master'}else{'follower'}
                $sample=& "$PSScriptRoot/clock-sample.ps1" -Wire $line -Index $lane -Role $role
                if($sample.sync -eq 'tracking') {
                    $lockedLanes[$lane]=$true
                }
                $sample | Select-Object @{N='Poll';E={$point.Sample}},@{N='Time_s';E={$point.Time}},* |
                    Export-Csv -LiteralPath "$folder/clock.csv" -Append
            }
        }
        if ($count%10 -eq 0 -or $frames -le $previous){Write-Host "sample=$count frames=$frames xruns=$($point.Xruns) gaps=$($point.Gaps)"}
        $previous=$frames
    }
} finally {
    # Bound the life of this exact test worker if a sampler or disk write fails.
    if(!$process.HasExited){
        $null=& $bin stop $process.Id
        if(!$process.WaitForExit(5000)){throw 'Isolated test engine failed to stop'}
    }
}
if($badClocks -or ($SyncClocks -and $lockedLanes.Count -ne ($Loopback.Length-1))){
    throw 'Clock samples failed or a follower never tracked within its correction range'
}
$final=Get-Content -LiteralPath "$folder/final.txt"
$final
"polls=$count ipc_failures=$failed stalled=$stalled"
if ($process.ExitCode -ne 0 -or $failed -or $stalled -or !$count -or
    $count -lt [math]::Floor($Seconds/($Interval+1))) {
    throw 'Incomplete polling or engine failure'
}
& "$PSScriptRoot/check-soak.ps1" -Report $final -Seconds $Seconds -Previous $previous
