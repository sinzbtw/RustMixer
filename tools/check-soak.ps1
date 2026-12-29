# Validate a completed 48 kHz analysis run separately from live endpoint access.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string[]]$Report,
    [Parameter(Mandatory)][ValidateRange(10,259200)][int]$Seconds,
    [Parameter(Mandatory)][long]$Previous
)
$ErrorActionPreference='Stop'
if ($Report.Count -ne 2 -or $Report[0] -notmatch '^elapsed_ms=(\d+) frames=(\d+) peak=\S+ xruns=0 discontinuities=0 ') {
    throw 'Missing final counters or interrupted audio'
}
$frames=[long]$Matches[2]
if ([long]$Matches[1] -lt 1000L*$Seconds -or $frames -lt $Previous -or $frames -le 0) {
    throw 'Short run or regressed frame count'
}
if ($Report[1] -notmatch '^Stats \{ (.+) \}$') {throw 'Missing engine statistics'}
$stats=@{}
foreach($pair in ($Matches[1] -split ', ')) {
    if($pair -notmatch '^([a-z0-9_]+): (\S+)$' -or $stats.ContainsKey($Matches[1])){
        throw "Malformed or duplicate engine counter"
    }
    $stats.Add($Matches[1],$Matches[2])
}
foreach($key in 'gaps','timeouts','empty','missed','dropped','non_finite','clipped','reopen_attempts','service_over_period'){
    if($stats[$key] -ne '0'){throw "Missing or nonzero $key"}
}
if($stats.rate -ne '48000' -or [long]$stats.produced_frames -ne $frames -or [long]$stats.work_events -le 0){
    throw 'Check sample rate, frame totals and processing events'
}
# The histogram groups every duration >= 4096 us into its last bucket.
# A maximum within budget proves the bound even for a saturated percentile.
$period=[long]$stats.period_us
$p99=[long]$stats.cost_p99_us
$maxUs=[long]$stats.cost_max_us
if(!$stats.ContainsKey('cost_p99_us') -or !$stats.ContainsKey('cost_max_us') -or
    $p99 -lt 0 -or $p99 -gt [math]::Min(4096L,$maxUs) -or $maxUs -ge $period){
    throw 'Invalid service timing or missed period'
}
if(2*$p99 -gt $period -or ($p99 -eq 4096 -and 2*$maxUs -gt $period)){
    throw 'Cannot establish p99 service time within half the period'
}
