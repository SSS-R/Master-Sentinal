# Measures an app the way the README's table does: time until its window shows
# something, then memory and processor time once it has settled.
#
#   pwsh scripts/measure.ps1 -Path target\release\MasterSentinal.exe
param(
    [Parameter(Mandatory)] [string] $Path,
    [int] $Starts = 5,
    [int] $SettleSeconds = 45,
    [int] $WatchSeconds = 60
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class Native {
    public struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
}
'@
$name = [IO.Path]::GetFileNameWithoutExtension($Path)

# A one-file Python app runs as two processes, so everything with the name counts.
function Get-All { Get-Process -Name $name -ErrorAction SilentlyContinue }
function Stop-All { Get-All | Stop-Process -Force; while (Get-All) { Start-Sleep -Milliseconds 100 } }

# An empty window does not count. Text or lines put several colours on a grid
# of points inside it.
function Test-Drawn {
    $window = Get-All | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -First 1
    $r = New-Object Native+Rect
    if (-not $window -or -not [Native]::GetWindowRect($window.MainWindowHandle, [ref] $r)) { return $false }
    $size = New-Object Drawing.Size (($r.Right - $r.Left - 40), ($r.Bottom - $r.Top - 80))
    if ($size.Width -lt 100 -or $size.Height -lt 100) { return $false }
    $picture = New-Object Drawing.Bitmap $size.Width, $size.Height
    [Drawing.Graphics]::FromImage($picture).CopyFromScreen($r.Left + 20, $r.Top + 60, 0, 0, $size)
    $colours = foreach ($x in 0..39) { foreach ($y in 0..29) {
        $picture.GetPixel($x * $size.Width / 40, $y * $size.Height / 30).ToArgb() } }
    $picture.Dispose()
    ($colours | Sort-Object -Unique).Count -ge 8
}
function Start-AndWait {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    Start-Process $Path
    while (-not (Test-Drawn)) {
        if ($clock.Elapsed.TotalSeconds -gt 60) { throw "$name showed nothing within a minute" }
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
    ShownAfterSeconds = [math]::Round(($times | Sort-Object)[[math]::Floor($Starts / 2)], 2)
    # What Task Manager's Processes page shows as Memory.
    PrivateMemoryMB    = [math]::Round(($private | Measure-Object WorkingSetPrivate -Sum).Sum / 1MB, 1)
    WorkingSetMB       = [math]::Round(($processes | Measure-Object WorkingSet64 -Sum).Sum / 1MB, 1)
    # Of one processor thread.
    IdleCpuPercent     = [math]::Round(($after - $before) / $WatchSeconds * 100, 2)
    Processes          = @($processes).Count
}
Stop-All
