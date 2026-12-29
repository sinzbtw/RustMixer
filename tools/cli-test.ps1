# Pure argument checks. Never open a stream on GitHub-hosted runners.
$ErrorActionPreference='Stop'
$engine = Join-Path $PSScriptRoot '../target/release/rustmixer-engine.exe'
$help = & $engine --help | Out-String
if($LASTEXITCODE -ne 0 -or $help -notmatch 'analyze'){throw "Missing engine help"}
foreach($bad in @(
    @('--seconds','0','--analyze'),
    @('--seconds','1','--capture','invalid','1001','--analyze'),
    @('--seconds','1','--capture','invalid','500','--silence-to','invalid')
)){
    $null=& $engine @bad 2>&1
    if($LASTEXITCODE -eq 0){throw 'Unsafe CLI arguments accepted'}
}
$global:LASTEXITCODE=0

# Synthetic counters only. Exercise the offline gate without touching audio devices.
& "$PSScriptRoot/test-clock-sample.ps1"
$check=Join-Path $PSScriptRoot 'check-soak.ps1'
$headline='elapsed_ms=10000 frames=480000 peak=0 xruns=0 discontinuities=0 revision=0'
$stats='Stats { produced_frames: 480000, gaps: 0, timeouts: 0, empty: 0, missed: 0, dropped: 0, non_finite: 0, clipped: 0, cost_max_us: 600, cost_p99_us: 500, work_events: 1000, rate: 48000, period_us: 1000, reopen_attempts: 0, service_over_period: 0 }'
& $check -Report @($headline,$stats) -Seconds 10 -Previous 470000
foreach($badStats in @(
    'Stats {'
    $stats.Replace('reopen_attempts: 0, ','')
    $stats.Replace('work_events: 1000','work_events: 0')
    $stats.Replace('500,','501,')
    $stats.Replace('600,','1000,')
    $stats.Replace('480000,','479999,')
    $stats.Replace('missed: 0','missed: 1')
    $stats.Replace('timeouts: 0, ','')
    $stats.Replace('gaps: 0','gaps: 1, gaps: 0')
    $stats.Replace('500,','4096,').Replace('600,','6000,').Replace('period_us: 1000,','period_us: 10000,')
)){
    try {
        & $check -Report @($headline,$badStats) -Seconds 10 -Previous 470000
    } catch {
        continue
    }
    throw "Invalid soak report passed: $badStats"
}
