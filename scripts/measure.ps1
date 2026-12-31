# Measures an app the way the README's table does: time until its window is
# there, then memory and processor time once it has settled.
#
#   pwsh scripts/measure.ps1 -Path target\release\MasterSentinal.exe
param(
    [Parameter(Mandatory)] [string] $Path,
    [int] $Starts = 5,
    [int] $SettleSeconds = 45,
    [int] $WatchSeconds = 60
)
$ErrorActionPreference = 'Stop'
$name = [IO.Path]::GetFileNameWithoutExtension($Path)

# A one-file Python app runs as two processes, so everything with the name counts.
function Get-All { Get-Process -Name $name -ErrorAction SilentlyContinue }
function Stop-All { Get-All | Stop-Process -Force; while (Get-All) { Start-Sleep -Milliseconds 100 } }
function Start-AndWait {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Start-Process $Path
    while (-not (Get-All | Where-Object { $_.MainWindowHandle -ne 0 })) {
        if ($clock.Elapsed.TotalSeconds -gt 60) { throw "$name showed no window within a minute" }
        Start-Sleep -Milliseconds 10
    }
    $clock.Elapsed.TotalSeconds
}

$times = foreach ($run in 1..$Starts) { Start-AndWait; Stop-All }
$null = Start-AndWait
Start-Sleep $SettleSeconds
$before = (Get-All | Measure-Object -Sum { $_.TotalProcessorTime.TotalSeconds }).Sum
Start-Sleep $WatchSeconds
$processes = Get-All
$after = ($processes | Measure-Object -Sum { $_.TotalProcessorTime.TotalSeconds }).Sum
$private = Get-CimInstance Win32_PerfRawData_PerfProc_Process | Where-Object { $_.IDProcess -in $processes.Id }

[pscustomobject]@{
    Exe                = (Split-Path $Path -Leaf)
    SizeMB             = [math]::Round((Get-Item $Path).Length / 1MB, 1)
    WindowAfterSeconds = [math]::Round(($times | Sort-Object)[[math]::Floor($Starts / 2)], 2)
    # What Task Manager's Processes page shows as Memory.
    PrivateMemoryMB    = [math]::Round(($private | Measure-Object WorkingSetPrivate -Sum).Sum / 1MB, 1)
    WorkingSetMB       = [math]::Round(($processes | Measure-Object WorkingSet64 -Sum).Sum / 1MB, 1)
    # Of one processor thread.
    IdleCpuPercent     = [math]::Round(($after - $before) / $WatchSeconds * 100, 2)
    Processes          = @($processes).Count
}
Stop-All
