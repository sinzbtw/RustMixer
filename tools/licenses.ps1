# Audit a locked target locally without running build scripts or uploading the graph.
param([string]$Target='x86_64-pc-windows-msvc')
$ErrorActionPreference='Stop'
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $data = cargo metadata --locked --offline --all-features --filter-platform $Target --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) {throw 'Fetch the locked crates first'}
    $lookup=@{}
    foreach ($p in $data.packages) { $lookup[$p.id]=$p }
    $queue=[Collections.Generic.Queue[string]]::new()
    $queue.Enqueue($data.resolve.root)
    $visited=@{}
    $edges=@{}
    foreach($node in $data.resolve.nodes){$edges[$node.id]=$node.deps}
    while ($queue.Count -gt 0) {
        $next=$queue.Dequeue()
        if($visited.ContainsKey($next)){continue}
        $visited[$next]=$true
        foreach ($dep in $edges[$next]){
            if(@($dep.dep_kinds | Where-Object { $_.kind -ne 'dev' }).Count) { $queue.Enqueue($dep.pkg) }
        }
    }
    $rows = foreach ($key in $visited.Keys) {
        if ($key -eq $data.resolve.root) { continue }
        $pkg=$lookup[$key]
        if (!$pkg.license) {throw "Needs manual license review: $($pkg.name) $($pkg.license_file)"}
        [pscustomobject]@{Name=$pkg.name; Version=$pkg.version; SPDX=$pkg.license}
    }
    $rows | Sort-Object Name,Version
} finally {
    Pop-Location
}
