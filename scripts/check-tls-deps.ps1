$ErrorActionPreference = 'Stop'
$lockfile = Get-Content -LiteralPath (Join-Path $PSScriptRoot '../Cargo.lock')
if ($lockfile -match '^name = "openssl-sys"$') {
    throw 'The Napas workspace must not link openssl-sys.'
}
if (-not ($lockfile -match '^name = "(boring-sys2?|btls-sys)"$')) {
    throw 'Expected BoringSSL bindings in the Discord dependency tree.'
}
Write-Output 'Cargo.lock: BoringSSL present, openssl-sys absent.'
