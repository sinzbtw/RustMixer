param([ValidateRange(5,600)][int]$Seconds=60,[string]$Run='local')
$ErrorActionPreference = 'Stop'
foreach ($mode in 'window','inspector','tray') {
    foreach ($program in 'slint-lab') {
        $exe = Get-Item "$PSScriptRoot/../target/release/$program.exe"
        if (Get-Process -Name $program -ErrorAction SilentlyContinue) { throw "Close the existing $program first" }
        $arguments = @("--seconds=$($Seconds+6)")
        if ($mode -ne 'window') { $arguments += "--$mode" }
        $caseName = "$Run-$program-$mode"
        Write-Host $caseName $exe.Length
        $process = Start-Process -FilePath $exe.FullName -ArgumentList $arguments -NoNewWindow -PassThru
        Start-Sleep -Seconds 2
        & "$PSScriptRoot/measure.ps1" -ProcessNames $program -Seconds $Seconds -Case $caseName
        if (!$process.WaitForExit(10000) -or $process.ExitCode -ne 0) { throw "Failed $caseName" }
    }
}
