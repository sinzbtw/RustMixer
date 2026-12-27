$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$links = [regex]'\]\(([^)#]+)(?:#[^)]*)?\)'
$issues = @(Get-ChildItem "$root/docs/issues" -Filter '*.md')
if ($issues.Count -eq 0) { throw 'Missing issue files' }
$backlog = Get-Content "$root/docs/backlog.md" -Raw
foreach ($task in $issues) {
    if (!$backlog.Contains("issues/$($task.Name)")) { throw "Unindexed issue: $task" }
}
$files = @(Get-ChildItem $root -File -Filter '*.md') + @(Get-ChildItem "$root/docs" -Recurse -File -Filter '*.md')
foreach ($doc in $files) {
    foreach ($link in $links.Matches((Get-Content -LiteralPath $doc.FullName -Raw))) {
        $path = $link.Groups[1].Value
        if ($path -match '^https?://') { continue }
        $location = Join-Path $doc.DirectoryName $path
        if (!(Test-Path -LiteralPath $location)) { throw "Missing $path in $doc" }
    }
}
$reports = Get-ChildItem "$root/docs/results" -Filter '*.csv'
foreach ($item in $reports) {
    if ($item.Name -eq 'virtual-reference.csv') {
        if (@(Import-Csv $item.FullName).Count -ne 44) {throw 'Invalid clock series'}
        continue
    }
    $summary = & "$PSScriptRoot/summary.ps1" -File $item.FullName | Out-String -Width 200
    if ($summary -notmatch 'TOTAL\s+CPU') { throw "Invalid data: $item" }
}
Write-Host "Checked $($files.Count) documents, $($issues.Count) issues and $($reports.Count) reports."
