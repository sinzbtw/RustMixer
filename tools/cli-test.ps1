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
