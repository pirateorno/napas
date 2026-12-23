# Napas on a made-up Telegram account, driven from the command line: open any screen, take a picture.
#   ./scripts/stage.ps1 start [-Show]                       build, launch (hidden unless -Show), unlock
#   ./scripts/stage.ps1 ui act q=path=telegram_service press wait=1
#   ./scripts/stage.ps1 click x=700 y=690 b=1 wait=1        b=1 is the right button
#   ./scripts/stage.ps1 grab out=C:/shot.png
#   ./scripts/stage.ps1 stop
# Every other command goes to Makepad's remote client as is; `help` lists them.
param([switch]$Show, [Parameter(ValueFromRemainingArguments)][string[]]$Command)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$remote = "$root/target/remote/debug/makepad-remote.exe"
$log = "$root/target/stage.log"

function Get-Stage {
    if (-not (Test-Path $log)) { return }
    $id = Select-String $log -Pattern 'remote\] pid=(\d+)' | ForEach-Object { $_.Matches[0].Groups[1].Value } | Select-Object -First 1
    if ($id) { Get-Process -Id $id -ErrorAction SilentlyContinue | Where-Object Name -eq 'stage' }
}

$stage = Get-Stage
if ($Command[0] -eq 'start') {
    if ($stage) { throw "The stage already runs (pid $($stage.Id)); stop it first" }
    if (-not (Test-Path $remote)) {
        # The client comes from the very Makepad revision Napas is built with.
        $rev = [regex]::Match((Get-Content "$root/Cargo.toml" -Raw), 'makepad-widgets = .*?rev = "(\w{7})').Groups[1].Value
        $cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$HOME/.cargo" }
        $manifest = (Resolve-Path "$cargo/git/checkouts/makepad-*/$rev/libs/remote/Cargo.toml").Path
        cargo build -j 4 --manifest-path $manifest --bin makepad-remote --target-dir "$root/target/remote"
        if ($LASTEXITCODE) { exit 1 }
    }
    cargo build --locked -j 4 --manifest-path "$root/Cargo.toml" -p napas-client --example stage
    if ($LASTEXITCODE) { exit 1 }
    if (Test-Path $log) { Remove-Item $log }
    # Through cmd: started directly, the stage would inherit the caller's output and keep it waiting.
    $arguments = if ($Show) { ' --show' }
    Start-Process cmd -WindowStyle Hidden -ArgumentList "/c `"`"$root/target/debug/examples/stage.exe`"$arguments 2> `"$log`"`""
    for ($i = 0; $i -lt 60 -and -not $stage; $i++) { Start-Sleep -Milliseconds 500; $stage = Get-Stage }
    if (-not $stage) { throw "The stage did not start, see $log" }
    & $remote app $stage.Id ui wait q=path=vault_password timeout_ms=15000
    & $remote app $stage.Id ui type q=path=vault_password t=stage
    & $remote app $stage.Id ui act q=path=vault_submit press wait=1
    & $remote app $stage.Id ui wait q=path=telegram_service timeout_ms=15000
    exit $LASTEXITCODE
}
if (-not $stage) { throw 'The stage is not running: ./scripts/stage.ps1 start' }
if ($Command[0] -eq 'stop') {
    & $remote app $stage.Id quit
    if (-not $stage.WaitForExit(5000)) { Stop-Process -Id $stage.Id }
    exit 0
}
& $remote app $stage.Id @Command
exit $LASTEXITCODE
