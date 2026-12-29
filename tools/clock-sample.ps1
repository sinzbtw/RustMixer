# Parse a local engine snapshot without exporting IDs, endpoint names, or QPC origins.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Wire,
    [Parameter(Mandatory)][ValidateRange(0,65535)][int]$Index,
    [Parameter(Mandatory)][ValidateSet('fixed','master','follower')][string]$Role,
    [ValidateRange(8000,192000)][int]$GraphRate=48000,
    [switch]$RequirePair
)
$ErrorActionPreference='Stop'
$fields='input rate mix frames ticks_100ns ppm windows rejected resets sync relative_ppb trim_ppb pairs src_frames src_ticks master_delta master_hz master_ticks start_skew end_skew queued high capacity'.Split(' ')
$tokens=$Wire.Trim().Split(' ')
if($Wire.Length -gt 4096 -or $tokens.Length -ne $fields.Length){throw 'Incomplete input clock row'}
$sample=[ordered]@{}
for($i=0;$i -lt $fields.Length;$i++){
    $name=$fields[$i]
    $key,$raw=$tokens[$i].Split('=',2)
    if($key -cne $name){throw "Unexpected field $name"}
    if($name -eq 'sync'){
        if($raw -cnotmatch '^(fixed|master|waiting|tracking|limited|hold)$'){throw 'Invalid sync state'}
        $sample[$name]=$raw
    } elseif($name -eq 'ppm'){
        if($raw -cnotmatch '^(pending|-?[0-9]{1,8}\.[0-9]{3})$'){throw 'Invalid ppm value'}
        $sample[$name]=$raw
    } elseif($raw -cmatch '^-?[0-9]{1,19}$'){
        $sample[$name]=[long]$raw
        if($sample[$name] -lt 0 -and $name -notin 'relative_ppb','trim_ppb','start_skew','end_skew'){
            throw "Negative unsigned field $name"
        }
    } else {
        throw "Invalid numeric field $name"
    }
}
$point=[pscustomobject]$sample
if($point.input -ne $Index -or $point.mix -ne $GraphRate -or $point.rate -lt 8000 -or $point.rate -gt 192000 -or
    $point.queued -gt $point.high -or $point.high -gt $point.capacity -or !$point.capacity){
    throw 'Mismatched port, rate or queue capacity'
}
if([math]::Abs($point.trim_ppb) -gt 1000000 -or [math]::Abs($point.relative_ppb) -gt 2000000){
    throw 'Correction or relative rate exceeds the allowed range'
}
if ($Role -eq 'follower') {
    if($point.sync -notin 'waiting','hold','tracking','limited'){
        throw 'Wrong follower role'
    }
} elseif($Role -cne $point.sync -or $point.relative_ppb -or $point.trim_ppb -or $point.pairs){
    throw 'Wrong master or fixed-lane state'
}
if($RequirePair -and $Role -eq 'follower' -and $point.sync -ne 'tracking'){
    throw 'Follower lacks an unsaturated clock pair'
}
if ($point.sync -in 'tracking','limited') {
    if(!$point.pairs -or !$point.src_frames -or !$point.master_delta -or !$point.master_hz -or
        $point.src_ticks -lt 20000000 -or $point.src_ticks -gt 40000000 -or
        $point.master_ticks -lt 20000000 -or $point.master_ticks -gt 40000000 -or
        [Math]::Abs($point.start_skew) -gt 500000 -or [Math]::Abs($point.end_skew) -gt 500000 -or
        $point.src_ticks-$point.master_ticks -ne $point.end_skew-$point.start_skew){
        throw 'Unpaired device clock interval'
    }
    $slaveHz=1e7*$point.src_frames/$point.src_ticks
    $masterHz=1e7*$point.master_delta/$point.master_ticks
    $raw=1e9*(1.0-($masterHz/$point.master_hz)/($slaveHz/$point.rate))
    if([Math]::Abs($masterHz/$point.master_hz-1) -gt 0.005 -or [Math]::Abs($slaveHz/$point.rate-1) -gt 0.005 -or
        [Math]::Abs($point.relative_ppb-$raw) -gt 0.501) {
        throw 'Relative rate disagrees with reported device positions and QPC'
    }
} elseif($point.src_frames -or $point.src_ticks -or $point.master_delta -or $point.master_hz -or
         $point.master_ticks -or $point.start_skew -or $point.end_skew -or $point.relative_ppb) {
    throw 'Stale clock evidence survived a loss of lock'
}
$point
