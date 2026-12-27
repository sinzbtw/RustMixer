# Report locations only. Never echo candidate credentials or the machine name.
[CmdletBinding()]
param([switch]$History)
$ErrorActionPreference='Stop'
$patterns = [ordered]@{
    local = '(?i)(?:\b[A-Z]:[\\/]|/(?:Users|home)/[\w.-]+/|\\\\[\w.-]+\\(?:Users|home)\\)'
    privateKey = '-----BEGIN (?:RSA |EC |DSA |OPENSSH |ENCRYPTED )?PRIVATE KEY-----'
    github = '(?:gh[pousr]_[A-Za-z0-9_]{25,}|github_pat_[A-Za-z0-9_]{20,})'
    credentialUrl = '(?i)https?://[^/\s:@]+:[^/\s@]+@'
    cloud = '(?:AKIA|ASIA)[0-9A-Z]{16}|(?:sk-|xox[baprs]-)[A-Za-z0-9_-]{20,}'
    embeddedSecret = '(?i)\b(?:api[_-]?key|secret|password|token)\s*[:=]\s*["''][a-z0-9_+./=-]{14,}'
    deviceId = '\{0\.0\.[01]\.0+\}\.\{[0-9a-fA-F-]{36}\}'
    personalAddress = '(?i)\b[\w.+-]+@(?![\w.-]*noreply\.github\.com\b)(?:gmail|outlook|yandex|mail|icloud|protonmail)\.[a-z]+\b'
}
$findings=[Collections.Generic.List[string]]::new()
function Inspect-Text([string]$Label,[string]$Contents) {
    foreach ($test in $patterns.GetEnumerator()){
        if ($Contents -match $test.Value) { $findings.Add("$Label [$($test.Key)]") }
    }
}
$objects=@{}
function Read-Tree([string]$Ref) {
    if ($Ref) {
        $entries=git -c core.quotepath=false ls-tree -r $Ref
    } else {
        $entries=git -c core.quotepath=false ls-files -s
    }
    if ($LASTEXITCODE) {throw 'Cannot enumerate Git tree'}
    foreach ($entry in $entries){
        if ($entry -notmatch '^100(?:644|755) (?:blob )?([0-9a-f]+)(?: 0)?\t(.+)$'){throw 'Review symlink, submodule or unmerged file'}
        $oid=$Matches[1]
        $name=$Matches[2]
        if($name -match '(^|/)(?:[^/]*-Specification\.md|target|measurements|private|\.env[^/]*|\.ssh|credentials)(?:/|$)|\.(?:pem|key|pfx|dll|p12|dmp|wav|flac|raw|exe|pdb|etl|sys|cat|zip|db)$'){
            $findings.Add("$name [restricted file]")
        }
        if(!$objects.ContainsKey($oid)){$objects[$oid]=$name}
    }
}
Read-Tree ''
if($History){
    $commits = @(git rev-list --all)
    if($LASTEXITCODE){throw 'Cannot read history'}
    foreach($commit in $commits){
        Read-Tree $commit
        $meta = git show -s --format='%an <%ae> %cn <%ce> %B' $commit
        if($LASTEXITCODE){throw 'Missing commit metadata'}
        Inspect-Text $commit ($meta -join "`n")
        $mail = git show -s --format='%ae%n%ce' $commit
        if(@($mail | Where-Object {$_ -notmatch '@users\.noreply\.github\.com$'}).Count){$findings.Add("$commit [public author review required]")}
    }
    Write-Host "History inspected: $($commits.Count) commits"
}
# Read all reviewed text blobs in one Git process, using exact byte sizes to avoid delimiter injection.
$start=[Diagnostics.ProcessStartInfo]::new('git','cat-file --batch')
$start.UseShellExecute=$false
$start.RedirectStandardInput=$true
$start.RedirectStandardOutput=$true
$git=[Diagnostics.Process]::Start($start)
$reader=[IO.BinaryReader]::new($git.StandardOutput.BaseStream)
try {
    foreach($entry in $objects.GetEnumerator()){
        $git.StandardInput.WriteLine($entry.Key)
        $git.StandardInput.Flush()
        $header=[Text.StringBuilder]::new()
        while(($c=$reader.ReadByte()) -ne 10) { $null=$header.Append([char]$c) }
        if($header.ToString() -notmatch '^([0-9a-f]+) blob (\d+)$' -or $Matches[1] -ne $entry.Key) {throw 'Invalid object header'}
        $length=[int]$Matches[2]
        if($length -gt 2MB){throw "Review oversized file $($entry.Value)"}
        $bytes=$reader.ReadBytes($length)
        if($bytes.Length -ne $length -or $reader.ReadByte() -ne 10){throw 'Corrupt Git stream'}
        $content=[Text.UTF8Encoding]::new($false,$true).GetString($bytes)
        if ($content.Contains([char]0)) {throw "Binary content in $($entry.Value)"}
        Inspect-Text $entry.Value $content
    }
} finally {
    $git.StandardInput.Close()
    $reader.Dispose()
    $git.WaitForExit()
    $git.Dispose()
}
if($findings.Count){throw "Manual review required: $($findings -join ', ')"}
Write-Host "Inspected $($objects.Count) unique UTF8 blobs. No matching private paths, device IDs or credential patterns."
