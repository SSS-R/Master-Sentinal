# Runs sentinal.exe in a virtual PC that has what build machines lack: failing
# SATA and NVMe drives, a USB drive and a worn battery. Then checks that the
# diagnosis names them.
#
# Needs administrator rights, MSYS2, and Windows' recovery image, which is what
# the virtual PC starts. GitHub's Windows machines have all three.
param([Parameter(Mandatory)] [string] $Program, [string] $Work = 'D:\virtual-pc', [int] $MinutesToWait = 12)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
New-Item -ItemType Directory -Force $Work, "$Work\image" | Out-Null

function Invoke-DiskPart([string[]] $lines) {
    Set-Content "$Work\diskpart.txt" $lines -Encoding ascii
    diskpart /s "$Work\diskpart.txt" | Out-Null
    if ($LASTEXITCODE) { throw "diskpart failed: $($lines -join '; ')" }
}

Write-Host 'Installing QEMU'
& C:\msys64\usr\bin\pacman.exe -Sy --noconfirm --needed mingw-w64-ucrt-x86_64-qemu | Out-Null
$qemu = 'C:\msys64\ucrt64'
$env:PATH = "$qemu\bin;$env:PATH"

Write-Host 'Putting the program into the recovery image'
$image = "$Work\boot.wim"
[IO.File]::Copy('C:\Recovery\WindowsRE\Winre.wim', $image, $true)
[IO.File]::SetAttributes($image, 'Normal')
dism /English /Quiet /Mount-Wim "/WimFile:$image" /Index:1 "/MountDir:$Work\image"
$system = "$Work\image\Windows\System32"
Copy-Item $Program "$system\sentinal.exe"
Copy-Item "$here\diagnose.cmd" $system
Set-Content "$system\winpeshl.ini" "[LaunchApps]`r`n%SYSTEMROOT%\System32\cmd.exe, /c %SYSTEMROOT%\System32\diagnose.cmd" -Encoding ascii
dism /English /Quiet /Unmount-Wim "/MountDir:$Work\image" /Commit
if ($LASTEXITCODE) { throw 'the recovery image could not be changed' }

Write-Host 'Making the drives'
$boot = "$Work\boot.vhd"
Invoke-DiskPart "create vdisk file=$boot maximum=2500 type=fixed", "select vdisk file=$boot", 'attach vdisk', 'convert gpt',
    'create partition primary', 'format fs=fat32 quick', 'assign letter=P'
New-Item -ItemType Directory -Force P:\EFI\Boot, P:\EFI\Microsoft\Boot, P:\boot, P:\sources | Out-Null
Copy-Item C:\Windows\Boot\EFI\bootmgfw.efi P:\EFI\Boot\bootx64.efi
Copy-Item C:\Windows\Boot\DVD\EFI\BCD P:\EFI\Microsoft\Boot
Copy-Item C:\Windows\Boot\DVD\EFI\boot.sdi P:\boot
Move-Item $image P:\sources
Invoke-DiskPart "select vdisk file=$boot", 'detach vdisk'
foreach ($drive in 'hdd', 'ssd', 'nvme', 'usb') { qemu-img create -q -f raw "$Work\$drive.img" 64M }

# QEMU's SATA drives always report good values from a fixed table. In a copy of
# QEMU, the table says 18 replaced sectors, past the limit, and 16 unreadable.
$program = [IO.File]::ReadAllBytes("$qemu\bin\qemu-system-x86_64.exe")
$latin = [Text.Encoding]::GetEncoding(28591)
$text = $latin.GetString($program)
function Set-Reading([int[]] $old, [int[]] $new) {
    $at = $text.IndexOf($latin.GetString([byte[]]($old | ForEach-Object { [BitConverter]::GetBytes($_) })), [StringComparison]::Ordinal)
    if ($at -lt 0) { throw "this QEMU has no reading $($old[0])" }
    [Buffer]::BlockCopy($new, 0, $program, $at, 4 * $new.Length)
}
Set-Reading 5, 3, 0, 100, 100, 0, 0, 0, 0, 0, 0, 36 5, 3, 0, 30, 30, 18, 0, 0, 0, 0, 0, 36
Set-Reading 12, 3, 0, 100, 100, 0, 0, 0, 0, 0, 0, 0 197, 18, 0, 100, 100, 16, 0, 0, 0, 0, 0, 0
[IO.File]::WriteAllBytes("$qemu\bin\qemu-failing.exe", $program)
Copy-Item "$here\battery.aml" $Work

Write-Host 'Starting the virtual PC'
$arguments = '-machine q35 -accel whpx -accel tcg -cpu EPYC -smp 4 -m 4096 -display none -no-reboot -qmp tcp:127.0.0.1:4444,server',
    "-drive if=pflash,format=raw,readonly=on,file=$qemu\share\qemu\edk2-x86_64-code.fd",
    "-drive if=none,id=boot,format=vpc,file=boot.vhd -device ide-hd,drive=boot,bus=ide.0,bootindex=0",
    "-drive if=none,id=hdd,format=raw,file=hdd.img -device ide-hd,drive=hdd,bus=ide.1,serial=H1,rotation_rate=7200,model=TESTHDD",
    "-drive if=none,id=ssd,format=raw,file=ssd.img -device ide-hd,drive=ssd,bus=ide.2,serial=S1,rotation_rate=1,model=TESTSSD",
    "-drive if=none,id=nvme,format=raw,file=nvme.img -device nvme,drive=nvme,serial=N1,id=health",
    "-device qemu-xhci -drive if=none,id=usb,format=raw,file=usb.img -device usb-storage,drive=usb",
    '-acpitable file=battery.aml'
$pc = Start-Process "$qemu\bin\qemu-failing.exe" ($arguments -join ' ') -WorkingDirectory $Work -PassThru -NoNewWindow
# It waits for this connection before it starts. The NVMe drive says that it
# has become unreliable.
Start-Sleep 3
$control = New-Object Net.Sockets.TcpClient '127.0.0.1', 4444
$writer = New-Object IO.StreamWriter $control.GetStream()
$writer.WriteLine('{"execute":"qmp_capabilities"}')
$writer.WriteLine('{"execute":"qom-set","arguments":{"path":"/machine/peripheral/health","property":"smart_critical_warning","value":4}}')
$writer.Flush()
if (-not $pc.WaitForExit($MinutesToWait * 60000)) { $pc.Kill(); $pc.WaitForExit() }

Write-Host 'Reading the diagnosis'
Invoke-DiskPart "select vdisk file=$boot", 'attach vdisk'
Start-Sleep 3
$found = Get-PSDrive -PSProvider FileSystem | ForEach-Object { "$($_.Root)diagnosis.json" } | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $found) { throw 'the virtual PC left no diagnosis' }
$result = Get-Content $found -Raw -Encoding UTF8 | ConvertFrom-Json
Invoke-DiskPart "select vdisk file=$boot", 'detach vdisk'
$findings = $result.diagnosis.findings | ForEach-Object { "[$($_.severity)] $($_.title): $($_.evidence -join '; ')" }
$findings

$script:missing = 0
function Expect([string] $what, $seen) {
    if ($seen) { Write-Host "ok: $what" } else { Write-Host "MISSING: $what"; $script:missing++ }
}
$drives = $result.snapshot.deep.drives.value
$battery = $result.snapshot.deep.battery.value
Expect 'a failing hard drive, with its counters' ($findings -match '^\[critical\] TESTHDD .*failure limit of 36; 18 bad spots .*16 spots')
Expect 'a failing SSD, without counters that are normal for an SSD' ($findings -match '^\[critical\] TESTSSD .*failure limit of 36$')
Expect 'an NVMe drive that calls itself unreliable' ($findings -match '^\[critical\] QEMU NVMe .*unreliable')
Expect 'a temperature from packed data' (($drives | Where-Object model -eq TESTHDD).temperature_c -eq 31)
Expect 'no claim about the USB drive' (($drives | Where-Object bus -eq USB).smart.status -eq 'unsupported')
Expect 'a worn battery' ($battery.design_mwh -eq 50000 -and $battery.full_mwh -eq 30000 -and $battery.cycles -eq 321 -and -not $battery.on_mains)
exit $script:missing
