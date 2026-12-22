# Full local check: every napas-client feature combination, workspace tests, Clippy, cargo audit
# and the TLS guard, one after another with two build jobs. Exit code 1 if anything fails.
#   ./scripts/check-all.ps1            # everything
#   ./scripts/check-all.ps1 -Quick     # feature checks + TLS guard only
param([switch]$Quick)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$combos = [ordered]@{
    'default'             = @()
    'discord-login'       = @('--features', 'discord-login')
    'all-features'        = @('--all-features')
    'no-default'          = @('--no-default-features')
    'fixture+discord'     = @('--no-default-features', '--features', 'fixture-preview,discord-login')
    'telegram-minimal'    = @('--no-default-features', '--features', 'telegram')
}

# One build at a time with two jobs: the PC stays usable (parallel builds froze it).
$env:CARGO_BUILD_JOBS = '2'
$failed = @()
foreach ($name in $combos.Keys) {
    $cargoArgs = @('check', '--locked', '-p', 'napas-client', '--tests') + $combos[$name]
    $ErrorActionPreference = 'Continue'
    $output = & cargo @cargoArgs 2>&1 | Out-String
    $ErrorActionPreference = 'Stop'
    if ($LASTEXITCODE -eq 0) { Write-Host "ok    check $name" -ForegroundColor Green }
    else {
        Write-Host "FAIL  check $name" -ForegroundColor Red
        Write-Host (($output -split "`n" | Select-String -Pattern '^(error|warning)' -Context 0, 6) -join "`n")
        $failed += "check $name"
    }
}

function Step($name, [scriptblock]$command) {
    $global:LASTEXITCODE = 0
    # Cargo writes progress to stderr: with 'Stop' PowerShell would take that for a failure.
    $ErrorActionPreference = 'Continue'
    $ok = try { & $command; $LASTEXITCODE -eq 0 } catch { Write-Host $_; $false }
    $ErrorActionPreference = 'Stop'
    if ($ok) { Write-Host "ok    $name" -ForegroundColor Green }
    else { Write-Host "FAIL  $name" -ForegroundColor Red; $script:failed += $name }
}

# The guard throws on a bad lockfile; it sets no exit code.
Step 'tls guard' { & "$PSScriptRoot/check-tls-deps.ps1" | Out-Host }
if (-not $Quick) {
    Step 'tests' { cargo test --locked --workspace --all-features 2>&1 | Select-String 'test result|FAILED|panicked' | Out-Host }
    Step 'clippy' { cargo clippy --locked --workspace --all-features --all-targets 2>&1 | Select-String '^error' -Context 0, 4 | Out-Host }
    if (Get-Command cargo-audit -ErrorAction SilentlyContinue) {
        Step 'audit' { cargo audit --no-fetch 2>&1 | Out-Host }
    } else { Write-Host 'skip  audit (cargo install cargo-audit)' -ForegroundColor Yellow }
}

if ($failed) { Write-Host "`nFailed: $($failed -join ', ')" -ForegroundColor Red; exit 1 }
Write-Host "`nAll checks passed" -ForegroundColor Green
