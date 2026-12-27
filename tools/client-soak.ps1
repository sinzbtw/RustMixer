# Local analysis only. The caller opts into a specific render loopback.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$Loopback,
    [ValidateRange(1,100)][int]$Cycles=10,
    [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run='attach'
)
$ErrorActionPreference = 'Stop'
if($Loopback.Contains('"')) {throw 'Use the device ID instead'}
$root=(Resolve-Path "$PSScriptRoot/..").Path
$engine="$root/target/release/rustmixer-engine.exe"
$ui="$root/target/release/slint-lab.exe"
$folder="$root/measurements/$Run"
if (Test-Path -LiteralPath $folder){throw 'Use a unique -Run value'}
New-Item -ItemType Directory -Path $folder | Out-Null
$limit=$Cycles*7+15
$arguments=@('--seconds',$limit,'--analyze','--loopback',('"'+$Loopback+'"'),'500')
$server=Start-Process -FilePath $engine -ArgumentList $arguments -PassThru -NoNewWindow -RedirectStandardOutput "$folder/engine.txt"
function Query-Health {
    $line=& $engine status $server.Id | Out-String
    if($LASTEXITCODE -or $line -notmatch 'frames=(\d+) .*xruns=(\d+) discontinuities=(\d+)'){throw 'Missing or invalid status'}
    [pscustomobject]@{Frames=[long]$Matches[1]; Xruns=[long]$Matches[2]; Gaps=[long]$Matches[3]}
}
try {
    Start-Sleep -Milliseconds 650
    $previous=Query-Health
    for ($i=1; $i -le $Cycles; $i++){
        $trace="$folder/ui-$i.txt"
        $crash=$i -eq $Cycles
        $mode=if ($crash){60}else{2}
        $client=Start-Process $ui -PassThru -NoNewWindow -ArgumentList @('--engine',$server.Id,"--seconds=$mode",'--trace-ipc') -RedirectStandardOutput $trace
        if($crash){
            Start-Sleep -Milliseconds 1900
            if($client.HasExited){throw 'Client died before termination check'}
            # Only the disposable child launched above. Never kill an existing UI or audio server.
            $client.Kill()
        }
        if (!$client.WaitForExit(5500)){throw 'Client timed out'}
        if (!$crash -and $client.ExitCode -ne 0){throw "Slint failed to detach at cycle $i"}
        $data = @(Get-Content $trace | Where-Object {$_ -like 'engine_frames=*'})
        if ($data.Count -lt 2){throw 'No telemetry from engine'}
        $now = Query-Health
        if ($now.Frames -le $previous.Frames){throw 'Stopped engine clock'}
        [pscustomobject]@{Client=$i; Terminated=$crash; Snapshots=$data.Count; Frames=$now.Frames; Xruns=$now.Xruns; Gaps=$now.Gaps} |
            Export-Csv -LiteralPath "$folder/clients.csv" -Append
        "trial=$i crash=$crash updates=$($data.Count) frames=$($now.Frames) xruns=$($now.Xruns) gaps=$($now.Gaps)"
        $previous=$now
    }
    $name="RustMixer.v1.$($server.Id)"
    # Malformed wire version (all zeros), then one connection that holds the server open.
    foreach($invalid in $true,$false){
        $pipe=[IO.Pipes.NamedPipeClientStream]::new('.', $name,[IO.Pipes.PipeDirection]::InOut,[IO.Pipes.PipeOptions]::Asynchronous,[Security.Principal.TokenImpersonationLevel]::Anonymous)
        try{
            $pipe.Connect(1000)
            if($invalid){
                $message=[byte[]]::new(16)
                $pipe.Write($message,0,$message.Length)
                $buf=[byte[]]::new(64)
                $read=$pipe.ReadAsync($buf,0,$buf.Length)
                if(!$read.Wait(1000) -or [Text.Encoding]::UTF8.GetString($buf,0,$read.Result) -ne 'invalid request'){throw 'Unexpected invalid version response'}
            } else {
                $pipe.Write([byte[]](82,77,48,49,0,0,0,0,0,0,0,0,0,0,0,0),0,16)
                Start-Sleep -Milliseconds 700
            }
        }finally{$pipe.Dispose()}
        $current=Query-Health
        if ($current.Frames -le $previous.Frames){throw 'No progress after hostile client'}
        $previous=$current
    }
} finally {
    if(!$server.HasExited){& $engine stop $server.Id}
    if(!$server.WaitForExit(4000)){throw "Server did not stop in time"}
}
$latencies=@(Get-Content -Path "$folder/ui-*.txt" | ForEach-Object {
    if($_ -match '^engine_frames=\d+ .*ipc_us=(\d+)$'){[long]$Matches[1]}
} | Sort-Object)
$n=$latencies.Count
if($n -lt 2*$Cycles){throw 'Missing IPC samples'}
$p50=$latencies[[math]::Ceiling(0.50*$n)-1]
$p95=$latencies[[math]::Ceiling(0.95*$n)-1]
$p99=$latencies[[math]::Ceiling(0.99*$n)-1]
"ipc_count=$n p50_us=$p50 p95_us=$p95 p99_us=$p99 max_us=$($latencies[-1])"
$final=Get-Content "$folder/engine.txt"
$final
if($server.ExitCode -ne 0 -or $previous.Xruns -ne 0 -or $previous.Gaps -ne 0 -or $final[0] -notmatch 'xruns=0 discontinuities=0'){throw 'Acceptance needs investigation'}
