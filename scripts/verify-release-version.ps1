param(
  [Parameter(Mandatory = $true)]
  [string]$Tag
)

$ErrorActionPreference = "Stop"

function Get-NormalizedVersion([string]$Value) {
  $trimmed = $Value.Trim()
  if ($trimmed.StartsWith("v") -or $trimmed.StartsWith("V")) {
    $trimmed = $trimmed.Substring(1)
  }
  if ($trimmed -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') {
    throw "Version '$Value' is not valid semver."
  }
  return $trimmed
}

if ($Tag -notmatch '^[vV]\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') {
  throw "Release tag '$Tag' must start with v and use MAJOR.MINOR.PATCH (example: v0.1.0)."
}

$expected = Get-NormalizedVersion $Tag
$packageJson = Get-NormalizedVersion ((Get-Content package.json -Raw | ConvertFrom-Json).version)
$tauriConf = Get-NormalizedVersion ((Get-Content src-tauri/tauri.conf.json -Raw | ConvertFrom-Json).version)

$cargoToml = Get-Content Cargo.toml -Raw
if ($cargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
  throw "Could not read workspace.package.version from Cargo.toml."
}
$cargoVersion = Get-NormalizedVersion $Matches[1]

$srcTauriCargo = Get-Content src-tauri/Cargo.toml -Raw
if ($srcTauriCargo -notmatch 'version\.workspace\s*=\s*true' -and $srcTauriCargo -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
  throw "src-tauri/Cargo.toml must inherit or declare a package version."
}
if ($srcTauriCargo -match '(?m)^version\s*=\s*"([^"]+)"') {
  $srcTauriVersion = Get-NormalizedVersion $Matches[1]
  if ($srcTauriVersion -ne $expected) {
    throw "Release tag $Tag resolves to $expected, but src-tauri/Cargo.toml is $srcTauriVersion."
  }
}

$fields = @{
  "package.json" = $packageJson
  "Cargo.toml workspace.package.version" = $cargoVersion
  "src-tauri/tauri.conf.json" = $tauriConf
}

foreach ($entry in $fields.GetEnumerator()) {
  if ($entry.Value -ne $expected) {
    throw "Release tag $Tag resolves to $expected, but $($entry.Key) is $($entry.Value)."
  }
}

Write-Host "Release tag $Tag matches package.json, workspace Cargo.toml, src-tauri/Cargo.toml, and tauri.conf.json ($expected)."
