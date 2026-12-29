# Local test with two explicitly selected loopbacks. No playback, recording or test signals.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string[]]$Loopback,
    [Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run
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
$arguments=@('--seconds',45,'--analyze')
foreach($endpoint in $Loopback){$arguments+=@('--loopback',('"'+$endpoint+'"'),'500')}
$server=Start-Process $engine -ArgumentList $arguments -NoNewWindow -PassThru -RedirectStandardOutput "$folder/engine.txt"
function Read-Mixer {
    $raw=& $engine mixer $server.Id
    if($LASTEXITCODE -ne 0 -or $raw -notmatch '^frames=(\d+) .*xruns=0 discontinuities=0 revision=(\d+) applied=(\d+) gains_permille=\[(\d+), (\d+)\] strips=\[([0-9a-f]+):[0-9a-f]+, ([0-9a-f]+):[0-9a-f]+\]$'){
        throw 'Invalid or interrupted mix'
    }
    [pscustomobject]@{ Frames=[long]$Matches[1]; Revision=[int]$Matches[2]; Applied=[int]$Matches[3]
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
    $trace="$folder/ui.txt"
    $client=Start-Process $ui -PassThru -NoNewWindow -ArgumentList @('--engine',$server.Id,'--seconds=5','--trace-ipc') -RedirectStandardOutput $trace
    try {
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
        if(!$client.WaitForExit(8500) -or $client.ExitCode){throw 'Slint client failed'}
    }finally{
        if(!$client.HasExited){$client.Kill()}
    }
    $received=@(Get-Content $trace | Where-Object {$_ -match '^engine_frames=\d+ applied=15 ipc_us=\d+$'})
    $end=Read-Mixer
    if (!$received.Count -or $end.Frames -le $during.Frames -or $during.Frames -le $start.Frames -or
        $end.Applied -ne 15 -or $end.Revision -ne 15 -or $end.StripA -ne 750 -or $end.StripB -ne 500) {
        throw 'Missing confirmed state after client exit'
    }
    "frames=$($end.Frames) revision=$($end.Applied) ack_samples=$($received.Count) gains=$($end.First),$($end.Second)"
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
