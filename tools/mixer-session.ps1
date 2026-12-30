# Local test with two explicitly selected loopbacks. No playback, recording or test signals.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string[]]$Loopback,
    [Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run,
    [ValidateRange(8000,192000)][int]$AnalysisRate = 48000,
    [switch]$SyncClocks
)
$ErrorActionPreference = 'Stop'
if ($Loopback.Count -ne 2 -or $Loopback[0] -eq $Loopback[1] -or
    ($Loopback | Where-Object { !$_.Trim() -or $_.Contains('"') -or $_.StartsWith('-') })){
    throw 'Choose two distinct render endpoint IDs'
}
$root=(Resolve-Path "$PSScriptRoot/..").Path
$engine="$root/target/release/rustmixer-engine.exe"
$ui="$root/target/release/slint-lab.exe"
$folder="$root/measurements/$Run"
if (Test-Path -LiteralPath $folder){throw 'Use a fresh case name'}
[void][IO.Directory]::CreateDirectory($folder)
$arguments=@('--seconds',45,'--analyze','--aux','--aux')
$arguments+=@('--analysis-rate',$AnalysisRate)
if($SyncClocks){$arguments+='--sync-clocks'}
foreach($endpoint in $Loopback){$arguments+=@('--loopback',('"'+$endpoint+'"'),'500')}
$server=Start-Process $engine -ArgumentList $arguments -NoNewWindow -PassThru -RedirectStandardOutput "$folder/engine.txt"
function Read-Mixer([int]$Bus=0) {
    $raw=& $engine --bus $Bus mixer $server.Id
    $raw=$raw -replace ' hold=(monitor|send) ', ' '
    $master=1000
    if($raw -match ' master=(\d+) '){
        $master=[int]$Matches[1]
        $raw=$raw.Replace(" master=$master "," ")
    }
    if($LASTEXITCODE -ne 0 -or !$raw.Contains(" bus=$Bus buses=3 strips=[")){throw "Wrong bus $Bus"}
    $raw=$raw.Replace(" bus=$Bus buses=3 strips=["," strips=[")
    if($LASTEXITCODE -ne 0 -or $raw -notmatch '^frames=(\d+) .*xruns=0 discontinuities=0 revision=(\d+) applied=(\d+) gains_permille=\[(\d+), (\d+)\] strips=\[([0-9a-f]+):[0-9a-f]+, ([0-9a-f]+):[0-9a-f]+\]$'){
        throw 'Invalid or interrupted mix'
    }
    [pscustomobject]@{ Master=$master; Frames=[long]$Matches[1]; Revision=[int]$Matches[2]; Applied=[int]$Matches[3]
        First=[int]$Matches[4]; Second=[int]$Matches[5]
        StripA=[Convert]::ToUInt32($Matches[6],16); StripB=[Convert]::ToUInt32($Matches[7],16) }
}
function Set-Strip([string]$Action,[int]$Port,[string[]]$Values){
    $null=& $engine $Action $server.Id $Port @Values
    if ($LASTEXITCODE -ne 0){throw "Rejected $Action"}
}
try {
    Start-Sleep -Milliseconds 650
    $start=Read-Mixer
    $aux=Read-Mixer 2
    if($aux.StripA -ne 1524 -or $aux.StripB -ne 1524){throw 'Auxiliary sends must start muted'}
    $trace="$folder/ui.txt"
    $client=Start-Process $ui -PassThru -NoNewWindow -ArgumentList @('--engine',$server.Id,'--seconds=5','--trace-ipc') -RedirectStandardOutput $trace
    $secondClient=$null
    $auxLog="$folder/aux.txt"
    try {
        $secondClient=Start-Process $ui -PassThru -NoNewWindow -ArgumentList @('--engine',$server.Id,'--bus=2','--seconds=5','--trace-ipc') -RedirectStandardOutput $auxLog
        Start-Sleep -Milliseconds 950
        Set-Strip mute 0 on
        Set-Strip gain 0 750
        Set-Strip solo 1 on
        Set-Strip balance 1 -350
        Set-Strip invert 1 on
        Set-Strip route 1 @('rl','on')
        Set-Strip tap 1 @('rl','pre')
        Set-Strip tap 0 @('rr','pre')
        $during=Read-Mixer
        if($during.First -ne 750 -or $during.Second -ne 500 -or $during.Revision -ne 8 -or
            ($during.StripA -shr 28) -ne 8 -or ($during.StripB -shr 28) -ne 2 -or
            ($during.StripA -band 1024) -eq 0 -or ($during.StripB -band 30720) -ne 22528) {
            throw 'Strip state mismatch'
        }
        $legacy=& $engine status $server.Id
        if($LASTEXITCODE -ne 0 -or $legacy -notmatch 'gains_permille=\[0, 500\]$'){throw 'Effective gain mismatch'}
        Set-Strip tap 0 @('rr','post')
        Set-Strip tap 1 @('rl','post')
        Set-Strip mute 0 off
        Set-Strip solo 1 off
        Set-Strip balance 1 0
        Set-Strip invert 1 off
        Set-Strip route 1 @('rl','off')
        $null=& $engine --bus 2 gain $server.Id 0 325
        if($LASTEXITCODE){throw 'Aux gain failed'}
        $null=& $engine --bus 2 mute $server.Id 0 off
        if($LASTEXITCODE){throw 'Aux unmute failed'}
        $null=& $engine --bus 2 solo $server.Id 0 on
        if($LASTEXITCODE){throw 'Aux solo failed'}
        $null=& $engine --bus 2 tap $server.Id 0 rr pre
        if($LASTEXITCODE){throw 'Aux tap failed'}
        $null=& $engine bus-mute $server.Id 2 on
        if($LASTEXITCODE){throw 'Bus mute failed'}
        $null=& $engine bus-gain $server.Id 2 620
        if($LASTEXITCODE -or (Read-Mixer 2).Master -ne 1644){throw 'Muted bus lost its stored gain'}
        $null=& $engine bus-mute $server.Id 2 off
        if($LASTEXITCODE){throw 'Bus unmute failed'}
        $link=& $engine bus-send $server.Id 0 2 on
        if($LASTEXITCODE -or $link -notmatch '^feed=0:1 .*revision=23 .*bus=2 buses=3 '){throw 'Bus connection failed'}
        $deadline=[Diagnostics.Stopwatch]::StartNew()
        while((Read-Mixer 2).Applied -ne 23){
            if($deadline.ElapsedMilliseconds -gt 900){throw 'Bus revision missed its deadline'}
            Start-Sleep -Milliseconds 20
        }
        Start-Sleep -Milliseconds 75
        $cycle=& $engine bus-send $server.Id 2 0 on 2>&1 | Out-String
        if(!$LASTEXITCODE -or $cycle -notlike '*This bus send would create a routing cycle*' -or (Read-Mixer 0).Revision -ne 23){throw 'Feedback protection failed'}
        $link=& $engine bus-send $server.Id 0 2 show
        if($LASTEXITCODE -or $link -notmatch '^feed=0:1 .*revision=23 applied=23 '){throw 'Accepted connection lost'}
        Start-Sleep -Milliseconds 450
        $link=& $engine bus-send $server.Id 0 2 off
        if($LASTEXITCODE -or $link -notmatch '^feed=0:0 .*revision=24 '){throw 'Bus disconnect failed'}
        if(!$secondClient.WaitForExit(8500) -or $secondClient.ExitCode){throw 'Aux client failed'}
        if(!$client.WaitForExit(8500) -or $client.ExitCode){throw 'Slint client failed'}
    }finally{
        if($secondClient -and !$secondClient.HasExited){$secondClient.Kill()}
        if(!$client.HasExited){$client.Kill()}
    }
    $received=@(Get-Content $trace | Where-Object {$_ -match '^engine_frames=\d+ applied=24 master=1000 ipc_us=\d+$'})
    $auxReceived=@(Get-Content $auxLog | Where-Object {$_ -match '^bus=2 engine_frames=\d+ applied=24 master=620 ipc_us=\d+$'})
    $seenLink=@(Get-Content $auxLog | Where-Object {$_ -match '^link=0>2 on=1 applied=23$'})
    $seenRemoval=@(Get-Content $auxLog | Where-Object {$_ -match '^link=0>2 on=0 applied=24$'})
    if(!$seenLink.Count -or !$seenRemoval.Count){throw 'Slint did not see both bus connection states'}
    $other=Read-Mixer 1
    $aux=Read-Mixer 2
    if($other.Master -ne 1000 -or $aux.Master -ne 620 -or !$auxReceived.Count -or $other.StripA -ne 1524 -or $other.StripB -ne 1524 -or
        $aux.StripA -ne (2147483648L + 2048 + 325) -or $aux.StripB -ne 1524 -or $aux.Applied -ne 24){
        throw 'Bus state or acknowledgement mismatch'
    }
    foreach($portIndex in @(0,1)) {
        $timing=& $engine clock $server.Id $portIndex
        if($LASTEXITCODE){throw 'Input clock request failed'}
        $role=if(!$SyncClocks){'fixed'}elseif(!$portIndex){'master'}else{'follower'}
        $pair=& "$PSScriptRoot/clock-sample.ps1" -Wire $timing -Index $portIndex -Role $role -GraphRate $AnalysisRate -RequirePair
        if(!$pair.high){throw 'No observed queue activity'}
        $timing
    }
    $end=Read-Mixer
    if ($end.Master -ne 1000 -or !$received.Count -or $end.Frames -le $during.Frames -or $during.Frames -le $start.Frames -or
        $end.Applied -ne 24 -or $end.Revision -ne 24 -or $end.StripA -ne 750 -or $end.StripB -ne 500) {
        throw 'Missing confirmed state after client exit'
    }
    "linked=$($seenLink.Count) unlinked=$($seenRemoval.Count) frames=$($end.Frames) revision=$($end.Applied) main_samples=$($received.Count) aux_samples=$($auxReceived.Count) gains=$($end.First),$($end.Second)"
} finally {
    if(!$server.HasExited){$null=& $engine stop $server.Id}
    if(!$server.WaitForExit(4000)){throw 'Test engine did not exit'}
}
$final=Get-Content "$folder/engine.txt"
$final
if($server.ExitCode -or $final.Count -ne 2 -or $final[0] -notmatch 'xruns=0 discontinuities=0 ' -or
    $final[1] -notmatch 'timeouts: 0,' -or $final[1] -notmatch 'service_over_period: 0 \}$'){
    throw 'Review the service counters'
}
