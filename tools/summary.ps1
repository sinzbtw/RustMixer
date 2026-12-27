param([Parameter(Mandatory)][string]$File)
$ErrorActionPreference = 'Stop'
Import-Csv -LiteralPath $File | Group-Object Process | ForEach-Object {
    $series = $_.Group
    foreach ($column in 'CPU','WS','PrivateWS','PrivateBytes','IOBytesSec') {
        $values = @($series | ForEach-Object { [double]($_.$column.Replace(',','.')) } | Sort-Object)
        $stats = $values | Measure-Object -Average -Maximum
        [pscustomobject]@{
            Process=$_.Name
            Metric=$column
            N=$values.Count
            Mean=[Math]::Round($stats.Average,4)
            P95=[Math]::Round($values[[Math]::Ceiling(0.95*$values.Count)-1],4)
            Peak=[Math]::Round($stats.Maximum,4)
        }
    }
} | Format-Table -AutoSize
