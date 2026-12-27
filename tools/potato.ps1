[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9_-]+$')][string]$Run,
    [Parameter(Mandatory)][ValidateSet('tray','mixer','extra')][string]$Mode,
    [Parameter(Mandatory)][ValidateRange(8000,768000)][int]$Hz,
    [Parameter(Mandatory)][ValidateRange(1,65536)][int]$Frames,
    [Parameter(Mandatory)][string]$Hardware,
    [Parameter(Mandatory)][string]$Routes,
    [Parameter(Mandatory)][string]$Effects,
    [string[]]$AdditionalProcesses=@(),
    [ValidateRange(5,86400)][int]$Seconds=300
)
$ErrorActionPreference='Stop'
$mixers = @(Get-Process | Where-Object ProcessName -like 'voicemeeter*')
$potato = @($mixers | Where-Object { $_.MainModule.FileVersionInfo.ProductName -like '*Potato*' })
if ($potato.Count -ne 1) {
    $products = ($mixers | ForEach-Object { $_.MainModule.FileVersionInfo.ProductName }) -join ', '
    throw "Need one running VoiceMeeter Potato. Detected products: $products"
}
$names = @((@($mixers.ProcessName) + $AdditionalProcesses) | Sort-Object -Unique)
$case = "potato-$Mode-$Run"
$folder = Join-Path $PSScriptRoot '../measurements'
New-Item -ItemType Directory -Path $folder -Force | Out-Null
$manifest = Join-Path $folder "$case.json"
if (Test-Path -LiteralPath $manifest) { throw 'Choose a different run name' }
[ordered]@{
    Product = $potato[0].MainModule.FileVersionInfo.ProductName
    Version = $potato[0].MainModule.FileVersionInfo.FileVersion
    Mode = $Mode
    SampleRate = $Hz
    BufferFrames = $Frames
    Devices = $Hardware
    Routes = $Routes
    Effects = $Effects
    Processes = $names
    OS = [Environment]::OSVersion.VersionString
    Cores = [Environment]::ProcessorCount
    Timestamp = [DateTimeOffset]::Now.ToString('o')
} | ConvertTo-Json | Set-Content -LiteralPath $manifest -Encoding utf8
& "$PSScriptRoot/measure.ps1" -ProcessNames $names -Seconds $Seconds -Case $case
