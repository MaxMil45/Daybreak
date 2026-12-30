# Builds the interface and the programs, then puts a runnable copy in dist\Daybreak. Installs nothing.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
function Invoke-Step([string]$dir, [scriptblock]$step) {
    Push-Location $dir
    try { & $step; if ($LASTEXITCODE) { throw "Failed: $step" } } finally { Pop-Location }
}
if (-not (Test-Path "$root\ui\node_modules")) { Invoke-Step "$root\ui" { npm ci } }
Invoke-Step "$root\ui" { npm run build }
Invoke-Step $root { cargo build --workspace --release --locked }
$out = "$root\dist\Daybreak"
New-Item -ItemType Directory -Force $out | Out-Null
foreach ($f in 'daybreak.exe', 'daybreak-worker.exe', 'daybreak_test_handler.dll', 'daybreak_test_handler.manifest') { Copy-Item "$root\target\release\$f" $out -Force }
Get-ChildItem $out | Select-Object Name, Length
