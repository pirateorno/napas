# Run alongside Napas. Compare the first and last hour under similar workloads.
param(
    [int]$ProcessId,
    [ValidateRange(1, 86400)][int]$IntervalSeconds = 60,
    [ValidateRange(2, 100000)][int]$Samples = 480,
    [string]$OutputPath = "napas-$(Get-Date -Format yyyyMMdd-HHmmss).csv"
)

$ErrorActionPreference = 'Stop'
if ($ProcessId) {
    $process = Get-Process -Id $ProcessId
} else {
    $matchesByName = @(Get-Process -Name napas-client)
    if ($matchesByName.Count -ne 1) { throw 'Select one Napas process with -ProcessId.' }
    $process = $matchesByName[0]
}

$clock = [Diagnostics.Stopwatch]::StartNew()
$lastTime = 0
$lastCpu = $process.TotalProcessorTime.TotalSeconds
$window = [Math]::Min([Math]::Floor($Samples / 2), [Math]::Max(1, [Math]::Floor(3600 / $IntervalSeconds)))
$rows = for ($i = 0; $i -lt $Samples; $i++) {
    Start-Sleep -Seconds $IntervalSeconds
    $process.Refresh()
    if ($process.HasExited) { throw "Process exited after $i samples. Measurement incomplete." }
    $now = $clock.Elapsed.TotalSeconds
    $cpu = $process.TotalProcessorTime.TotalSeconds
    $row = [pscustomobject]@{
        Utc = [DateTime]::UtcNow.ToString('o')
        ElapsedSeconds = [Math]::Round($now, 2)
        CpuPercent = [Math]::Round(100 * ($cpu - $lastCpu) / ($now - $lastTime) / [Environment]::ProcessorCount, 3)
        PrivateMiB = [Math]::Round($process.PrivateMemorySize64 / 1MB, 2)
        WorkingSetMiB = [Math]::Round($process.WorkingSet64 / 1MB, 2)
    }
    $row | Export-Csv -LiteralPath $OutputPath -NoTypeInformation -NoClobber -Append:($i -gt 0)
    $lastCpu = $cpu
    $lastTime = $now
    $row
}
foreach ($metric in 'CpuPercent', 'PrivateMiB', 'WorkingSetMiB') {
    $first = ($rows | Select-Object -First $window | Measure-Object $metric -Average).Average
    $last = ($rows | Select-Object -Last $window | Measure-Object $metric -Average).Average
    [pscustomobject]@{ Metric = $metric; FirstMean = $first; LastMean = $last; Change = $last - $first }
}
