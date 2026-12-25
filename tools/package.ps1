# Builds dist/rustysweep-<version>-x64.zip from the release binary, with rustysweep.exe at its root,
# and writes dist/addons-entry.json with the numbers the add-on list entry needs.
param()

$ErrorActionPreference = 'Stop'
$v = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$exe = "target/release/rustysweep.exe"
if (-not (Test-Path $exe)) { throw "no $exe - build the release first" }

New-Item -ItemType Directory -Force dist | Out-Null
$zip = "dist/rustysweep-$v-x64.zip"
if (Test-Path $zip) { Remove-Item $zip }
Compress-Archive -Path $exe -DestinationPath $zip -CompressionLevel Optimal
$sha = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
$size = (Get-Item $zip).Length

$entry = [ordered]@{
    version = $v
    file    = [ordered]@{
        url    = "https://github.com/pham-noah/rustysweep/releases/download/v$v/rustysweep-$v-x64.zip"
        sha256 = $sha
        size   = $size
    }
}
$entry | ConvertTo-Json -Depth 4 | Set-Content -Encoding utf8 dist/addons-entry.json
Write-Host "built $zip ($size bytes, sha256 $sha)"
