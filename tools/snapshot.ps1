[CmdletBinding()]
param([Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Case,[string]$Compare)
$ErrorActionPreference = 'Stop'
$folder = Join-Path $PSScriptRoot '../measurements'
New-Item -Path $folder -ItemType Directory -Force | Out-Null
$file = Join-Path $folder "$Case.tsv"
if(Test-Path -LiteralPath $file){throw 'Select a unique case name'}
$rows = & "$PSScriptRoot/../target/release/devices.exe" --snapshot
if($LASTEXITCODE -ne 0){throw 'Core Audio enumeration failed'}
$rows | Set-Content -LiteralPath $file -Encoding UTF8
$current = @($rows | ConvertFrom-Csv -Delimiter "`t")
$dupes = @($current | Group-Object flow,id -CaseSensitive | Where-Object Count -gt 1)
$current | Group-Object flow,state | Select-Object Name,Count
Write-Host "Repeated keys: $($dupes.Count)"
if($Compare){
    if($Compare -notmatch '^[a-zA-Z0-9_-]+$'){ throw 'Invalid run name' }
    $before = @(Get-Content -LiteralPath (Join-Path $folder "$Compare.tsv"))
    $changes = @(Compare-Object -ReferenceObject $before -DifferenceObject $rows -CaseSensitive)
    Write-Host "Changed rows (both sides): $($changes.Count)"
}
