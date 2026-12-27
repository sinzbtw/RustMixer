# Idempotent GitHub import. The approved, pushed tree is the only input.
[CmdletBinding()]
param([Parameter(Mandatory)][ValidatePattern('^[A-Za-z0-9-]+/RustMixer$')][string]$Repo,[switch]$Apply)
$ErrorActionPreference='Stop'
$OutputEncoding=[System.Text.UTF8Encoding]::new($false)
$env:GH_PROMPT_DISABLED='1'
function Api([string]$Path,[hashtable]$Body,[string]$Method='POST'){
    $route="repos/$Repo/$Path"
    if($Body){
        $result = $Body | ConvertTo-Json -Depth 8 -Compress | gh api $route -X $Method --input -
    }else{
        $result = gh api $route
    }
    if($LASTEXITCODE -ne 0){throw "GitHub failed for $Path. Inspect the server before continuing."}
    $result | ConvertFrom-Json
}
Push-Location (Join-Path $PSScriptRoot '..')
try{
    if(git status --porcelain -- docs/issues){throw 'Only published cards can be imported'}
    $sha=git rev-parse HEAD
    if($LASTEXITCODE -or $sha -ne (Api 'commits/main').sha){throw 'Source must match main'}
    $all = @(gh issue list --repo $Repo --state all --limit 2000 --json number,title,body,state | ConvertFrom-Json) | Where-Object number
    if($LASTEXITCODE){throw 'Issue inventory failed'}
    $known=@(gh label list --repo $Repo --limit 500 --json name --jq '.[].name')
    if($LASTEXITCODE){throw 'Label inventory failed'}
    $root="https://github.com/$Repo"
    foreach($task in Get-ChildItem docs/issues -File -Filter '*.md' | Sort-Object Name){
        $key=$task.BaseName
        $lines=Get-Content $task.FullName -Encoding utf8
        if($key -notmatch '^\d{2}\.\d{2}$' -or !$lines[0].StartsWith("# [$key] ")){throw "Invalid ID: $key"}
        $title=$lines[0].Substring(2)
        if($lines[2] -notmatch '`([a-z0-9-]+)`'){throw "No label $key"}
        $labels=@($Matches[1],"stage-$($key.Substring(0,2))")
        if ($lines[2] -match 'в работе') {$labels+='in-progress'}
        if ($key -in '00.01','00.04','00.05','00.06') {$labels+='hardware-lab'}
        if ($key -in '00.03','02.01') {$labels+='signing'}
        $marker="<!-- RustMixer-task:$key -->"
        $existing=@($all | Where-Object {$_.body.Contains($marker) -or $_.title.StartsWith("[$key] ")})
        if ($existing.Count -gt 1){throw "Duplicate $key"}
        if ($existing.Count){
            $issue=$existing[0]
        }else{
            Write-Host "Import $key"
            if(!$Apply){continue}
            foreach($label in $labels){
                if($known -notcontains $label){
                    $null=Api 'labels' @{name=$label;color=$(if($label -like 'stage-*'){'234879'}else{'137267'})}
                    $known+=$label
                }
            }
            $body=($lines[2..($lines.Length-1)] -join "`n").Trim()
            $body=$body.Replace('](../',"]($root/blob/main/docs/")
            $body+="`n`n[Исходная карточка]($root/blob/main/docs/issues/$key.md) · [План]($root/blob/main/docs/plan.md)`n`n$marker"
            $issue=Api 'issues' @{title=$title;body=$body;labels=$labels}
            if(!$issue.number){throw "No issue $key"}
        }
        # Never auto-close implementation tickets.
        if ($key -eq '00.02' -and $issue.state -ine 'closed' -and $Apply) {
            $issue=Api "issues/$($issue.number)" @{state='closed';state_reason='completed'} PATCH
        }
        Write-Host "$key #$($issue.number) $($issue.state)"
    }
}finally{
    Pop-Location
}
