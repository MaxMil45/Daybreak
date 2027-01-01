# Builds the interface and the programs, then puts a runnable copy in dist\Daybreak and a zip of it in dist, with the checksum of the zip. Installs nothing.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
function Invoke-Step([string]$dir, [scriptblock]$step) {
    Push-Location $dir
    try { & $step; if ($LASTEXITCODE) { throw "Failed: $step" } } finally { Pop-Location }
}
if (-not (Test-Path "$root\ui\node_modules")) { Invoke-Step "$root\ui" { npm ci } }
Invoke-Step "$root\ui" { npm run build }
# Rust keeps source paths for error messages. Shorten them so the programs do not contain your user name.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
$rustc = rustc --print sysroot
$before = $env:CARGO_ENCODED_RUSTFLAGS
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=home", "--remap-path-prefix=$rustc=rust", "--remap-path-prefix=$cargoHome=cargo", "--remap-path-prefix=$root=daybreak", '-Clink-arg=/PDBALTPATH:%_PDB%' -join [char]0x1f
try { Invoke-Step $root { cargo build --workspace --release --locked } } finally { $env:CARGO_ENCODED_RUSTFLAGS = $before }
$out = "$root\dist\Daybreak"
New-Item -ItemType Directory -Force $out | Out-Null
foreach ($f in 'daybreak.exe', 'daybreak-worker.exe', 'daybreak_test_handler.dll', 'daybreak_test_handler.manifest') { Copy-Item "$root\target\release\$f" $out -Force }
Copy-Item "$root\LICENSE" "$out\LICENSE.txt" -Force
Invoke-Step $root { node scripts/notices.mjs "$out\THIRD-PARTY-LICENCES.txt" }
$version = (Get-Content "$root\Cargo.toml" | Select-String '^version = "(.+)"').Matches[0].Groups[1].Value
$zip = "$root\dist\Daybreak-$version-windows-x64.zip"
Compress-Archive $out $zip -Force
# Same layout as sha256sum, so either tool can check the download.
$hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
[IO.File]::WriteAllText("$zip.sha256", "$hash  $(Split-Path $zip -Leaf)`n")
Get-ChildItem $out | Select-Object Name, Length
