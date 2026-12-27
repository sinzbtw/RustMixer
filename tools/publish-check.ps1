# Validate locally produced release inputs. No trust settings, hardware, or drivers are changed here.
param([Parameter(Mandatory)][string]$Bundle,[Parameter(Mandatory)][string]$Commit)
$ErrorActionPreference='Stop'
$root=(Get-Item -LiteralPath $Bundle).FullName
$evidence=Get-Content -Raw -LiteralPath "$root/acceptance.json" | ConvertFrom-Json
if($Commit -notmatch '^[a-f0-9]{40}$' -or $evidence.revision -cne $Commit){throw 'Mismatched source revision'}
foreach($check in 'resourceBudgets','roundTrip','stability','scaling','hardware','driverLifecycle','hlk','secureBoot','licenses','zeroCost','standalone'){
    if($evidence.$check -isnot [bool] -or !$evidence.$check){throw "Missing acceptance: $check"}
}
foreach($name in 'RustMixer-Setup.exe','RustMixer.sys','RustMixer.cat','RustMixer.inf','notices.txt','sources.zip'){
    $item=Get-Item -LiteralPath "$root/$name"
    if ($item.Length -eq 0 -or $item.Length -gt 1GB) {throw "Invalid size $name"}
    if((Get-FileHash $item.FullName -Algorithm SHA256).Hash -ne $evidence.sha256.$name){throw "Hash mismatch: $name"}
    if($item.Extension -in '.exe','.cat') {
        $sig=Get-AuthenticodeSignature $item.FullName
        if ($sig.Status -ne 'Valid') {throw "Invalid signature: $name"}
        if($item.Extension -eq '.cat' -and $sig.SignerCertificate.Subject -notmatch 'Microsoft Windows Hardware Compatibility Publisher'){ throw 'Unexpected driver catalog publisher' }
    }
}
$kit = Get-ChildItem -Path "${env:ProgramFiles(x86)}/Windows Kits/10/bin/*/x64/signtool.exe" | Sort-Object FullName -Descending | Select-Object -First 1
if ($null -eq $kit){throw 'Windows SDK missing'}
foreach($asset in 'RustMixer.sys','RustMixer.inf'){
    & $kit.FullName verify /kp /c "$root/RustMixer.cat" "$root/$asset"
    if($LASTEXITCODE -ne 0){throw "CAT does not cover $asset"}
}
Write-Host 'Hashes, package signatures and declared gates checked'
