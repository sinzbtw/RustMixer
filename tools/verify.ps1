$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$links = [regex]'\]\(([^)#]+)(?:#[^)]*)?\)'
$issues = @(Get-ChildItem "$root/docs/issues" -Filter '*.md')
if ($issues.Count -eq 0) { throw 'Missing issue files' }
$backlog = Get-Content "$root/docs/backlog.md" -Raw
foreach ($task in $issues) {
    if (!$backlog.Contains("issues/$($task.Name)")) { throw "Unindexed issue: $task" }
}
$required = @('LICENSE','LICENSE-GPL-3.0.txt','SECURITY.md','CONTRIBUTING.md','CODE_OF_CONDUCT.md',
    '.github/dependabot.yml','.github/ISSUE_TEMPLATE/config.yml','.github/ISSUE_TEMPLATE/bug.md',
    '.github/ISSUE_TEMPLATE/feature.md','.github/PULL_REQUEST_TEMPLATE.md')
foreach ($item in $required) {
    if (!(Test-Path -LiteralPath "$root/$item" -PathType Leaf)) { throw "Missing project file: $item" }
}
$english = Get-Content "$root/README.md" -Encoding UTF8 -Raw
$russian = Get-Content "$root/README.ru.md" -Encoding UTF8 -Raw
$language = [string]::Concat([char[]](0x420,0x443,0x441,0x441,0x43a,0x438,0x439))
if (!$english.StartsWith("**English** | [$language](README.ru.md)") -or
    !$russian.StartsWith("[English](README.md) | **$language**")) {
    throw 'Both README files need a language switch'
}
# Compare runnable examples and link targets after the language switch.
function Read-ExamplesAndLinks([string]$Text) {
    $content = $Text.Substring($Text.IndexOf("`n")).Replace("`r",'')
    [regex]::Matches($content, '(?s)```.*?```|\]\([^)]+\)') | ForEach-Object Value
}
if (Compare-Object (Read-ExamplesAndLinks $english) (Read-ExamplesAndLinks $russian)) {
    throw 'Keep README examples and link destinations in sync'
}
$files = @(Get-ChildItem $root -File -Filter '*.md' | Where-Object Name -NotLike '*-Specification.md') +
    @(Get-ChildItem "$root/docs","$root/.github" -Recurse -File -Filter '*.md')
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
    $summary = & "$PSScriptRoot/summary.ps1" -File $item.FullName | Out-String -Width 200
    if ($summary -notmatch 'TOTAL\s+CPU') { throw "Invalid data: $item" }
}
Write-Host "Checked $($files.Count) documents, $($issues.Count) issues and $($reports.Count) reports."
