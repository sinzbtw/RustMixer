[CmdletBinding()]
param(
    [Parameter(Mandatory,ParameterSetName='ByName')][string[]]$ProcessNames,
    [Parameter(Mandatory,ParameterSetName='ById')][ValidateNotNullOrEmpty()][int[]]$ProcessIds,
    [ValidateRange(2,86400)][int]$Seconds = 60,
    [Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Case
)
$ErrorActionPreference = 'Stop'
$directory = Join-Path $PSScriptRoot '..\measurements'
New-Item -ItemType Directory -Force -Path $directory | Out-Null
$file = Join-Path $directory "$Case.csv"
if (Test-Path -LiteralPath $file) { throw "Choose a unique case name for $file" }

$cores = [Environment]::ProcessorCount
$group = if ($PSCmdlet.ParameterSetName -eq 'ById') {
    Get-Process -Id ($ProcessIds | Sort-Object -Unique)
} else {
    Get-Process -Name $ProcessNames
}
$group = @($group | Sort-Object Id -Unique)
if (!$group.Count) {throw 'No running processes selected'}
$clock = [Diagnostics.Stopwatch]::StartNew()
$last = @{}
foreach ($p in $group) { $last[$p.Id] = $p.CPU }
$then = $clock.Elapsed.TotalSeconds
$filter = ($group | ForEach-Object { "IDProcess = $($_.Id)" }) -join ' OR '
while ($clock.Elapsed.TotalSeconds -lt $Seconds) {
    Start-Sleep -Milliseconds 1000
    $perf = @(Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter $filter)
    $now = $clock.Elapsed.TotalSeconds
    $records = foreach ($p in $group) {
        $p.Refresh()
        if ($p.HasExited) { throw "Process exited: $($p.Name)" }
        $counters = $perf | Where-Object IDProcess -eq $p.Id
        if ($null -eq $counters) { throw "Missing counters: $($p.Name)" }
        $cpu = $p.CPU
        [pscustomobject]@{
            Time = $now
            Process = $p.Name
            CPU = 100 * ($cpu - $last[$p.Id]) / ($cores * ($now - $then))
            WS = $counters.WorkingSet / 1MB
            PrivateWS = $counters.WorkingSetPrivate / 1MB
            PrivateBytes = $counters.PrivateBytes / 1MB
            IOBytesSec = $counters.IODataBytesPersec
        }
        $last[$p.Id] = $cpu
    }
    $then = $now
    $records | Export-Csv -LiteralPath $file -Append
    $sum = [ordered]@{Time=$now; Process='TOTAL'}
    foreach ($column in 'CPU','WS','PrivateWS','PrivateBytes','IOBytesSec') {
        $sum[$column] = ($records | Measure-Object $column -Sum).Sum
    }
    [pscustomobject]$sum | Export-Csv -LiteralPath $file -Append
}
& "$PSScriptRoot/summary.ps1" -File $file
