# Offline paired position and queue checks. No endpoints or external calls.
$ErrorActionPreference='Stop'
$check=Join-Path $PSScriptRoot 'clock-sample.ps1'
$valid='input=1 rate=48000 mix=44100 frames=96000 ticks_100ns=20000000 ppm=0.000 windows=1 rejected=0 resets=0 sync=tracking relative_ppb=0 trim_ppb=1260 pairs=1 src_frames=96000 src_ticks=20000000 master_delta=96000 master_hz=48000 master_ticks=20000000 start_skew=60000 end_skew=60000 queued=7 high=882 capacity=4054'
$call=@{Index=1;Role='follower';GraphRate=44100;RequirePair=$true}
$pair=& $check -Wire $valid @call
if($pair.queued -ne 7 -or $pair.pairs -ne 1){throw 'Valid clock row changed'}
$fast=$valid.Replace('src_ticks=20000000','src_ticks=20001000').Replace('end_skew=60000','end_skew=61000').Replace('relative_ppb=0','relative_ppb=-50000')
$test=& $check -Wire $fast @call
if($test.relative_ppb -ne -50000){throw 'Signed relative error changed'}
foreach($bad in @(
    $valid.Replace('sync=tracking','sync=limited')
    $valid.Replace('trim_ppb=1260','trim_ppb=1000001')
    $valid.Replace('src_ticks=20000000','src_ticks=1')
    $valid.Replace('master_ticks=20000000','master_ticks=0')
    $valid.Replace('end_skew=60000','end_skew=0')
    $valid.Replace('master_hz=48000','master_hz=0')
    $valid.Replace('src_frames=96000','src_frames=96002')
    $valid.Replace('relative_ppb=0','relative_ppb=1300')
    $valid.Replace('high=882','high=4055')
    $valid.Replace('queued=7','queued=884')
    $valid.Replace('pairs=1','pairs=0')
    $valid.Replace('sync=tracking','sync=hold')
    $valid.Replace('input=1','input=16385')
    $valid.Replace('input=1','input=-1')
    $valid.Replace('master_delta=96000','master_delta=99')
    $valid.Replace('rate=48000','rate=0')
    $valid.Replace('mix=44100','mix=48000')
    $valid.Replace('ppm=0.000','ppm=oops')
    $valid+' rate=48000'
    $valid.Replace('pairs=1','rate=48000')
)){
    try {
        $null=& $check -Wire $bad @call
    }catch{
        continue
    }
    throw 'Inconsistent clock evidence accepted'
}
$waiting=$valid -replace '(sync=)tracking', '$1waiting'
$waiting=$waiting -replace ' (src_frames|src_ticks|master_delta|master_hz|master_ticks|start_skew|end_skew|trim_ppb|pairs)=\d+',' $1=0'
$null=& $check -Wire $waiting -Role follower -Index 1 -GraphRate 44100
$null=& $check -Wire ($waiting.Replace('sync=waiting','sync=master')) -Role master -Index 1 -GraphRate 44100
$null=& $check -Wire ($waiting.Replace('sync=waiting','sync=fixed')) -Role fixed -Index 1 -GraphRate 44100
try {
    $null=& $check -Wire $waiting @call
} catch {
    return
}
throw 'Unmeasured follower passed the tracking check'
