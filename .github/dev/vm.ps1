# Boots this machine's own recovery Windows in QEMU with SATA, NVMe and USB drives and a battery, and runs the CLI there.
$ErrorActionPreference = 'Continue'
$w = 'D:\vm'; New-Item -ItemType Directory -Force $w, "$w\mnt" | Out-Null
$sw = [Diagnostics.Stopwatch]::StartNew(); function T($m) { Write-Host "@@ $([int]$sw.Elapsed.TotalSeconds)s $m" }
$pac = Start-Job { & C:\msys64\usr\bin\pacman.exe -Sy --noconfirm --needed mingw-w64-ucrt-x86_64-qemu 2>&1 | Select -Last 3 }
attrib -h -s C:\Recovery\WindowsRE\Winre.wim; Copy-Item C:\Recovery\WindowsRE\Winre.wim "$w\boot.wim"; attrib -r "$w\boot.wim"
T 'mount'; dism /English /Quiet /Mount-Wim /WimFile:$w\boot.wim /Index:1 /MountDir:$w\mnt
Copy-Item exe\sentinal.exe "$w\mnt\Windows\System32\sentinal.exe"
Set-Content "$w\mnt\Windows\System32\winpeshl.ini" "[LaunchApps]`r`n%SYSTEMROOT%\System32\cmd.exe, /c %SYSTEMROOT%\System32\run.cmd" -Encoding ascii
Set-Content "$w\mnt\Windows\System32\run.cmd" (@'
wpeinit
ping -n 20 127.0.0.1 >nul
sentinal.exe > X:\plain.txt 2>&1
echo exit %errorlevel% >> X:\plain.txt
sentinal.exe --json --names > X:\out.txt 2>&1
type X:\plain.txt
for %%d in (C D E F G H) do if exist %%d:\sources\boot.wim copy X:\*.txt %%d:\
echo finished
ping -n 15 127.0.0.1 >nul
wpeutil shutdown
ping -n 60 127.0.0.1 >nul
'@ -replace "`r?`n", "`r`n") -Encoding ascii
"drivers: " + ((Get-ChildItem "$w\mnt\Windows\System32\drivers" | ? Name -match 'cmbatt|battc|storahci|stornvme|uaspstor|usbstor').Name -join ' ')
T 'commit'; dism /English /Quiet /Unmount-Wim /MountDir:$w\mnt /Commit
T 'disk'
"create vdisk file=$w\boot.vhd maximum=2500 type=fixed","select vdisk file=$w\boot.vhd","attach vdisk","convert gpt","create partition primary","format fs=fat32 quick label=PE","assign letter=P" | Set-Content "$w\dp.txt" -Encoding ascii
diskpart /s "$w\dp.txt" | Select -Last 3
New-Item -ItemType Directory -Force P:\EFI\Boot,P:\EFI\Microsoft\Boot,P:\boot,P:\sources | Out-Null
Copy-Item C:\Windows\Boot\EFI\bootmgfw.efi P:\EFI\Boot\bootx64.efi
Copy-Item C:\Windows\Boot\DVD\EFI\BCD P:\EFI\Microsoft\Boot\BCD; Copy-Item C:\Windows\Boot\DVD\EFI\boot.sdi P:\boot\boot.sdi; Copy-Item "$w\boot.wim" P:\sources\boot.wim
Get-ChildItem P:\ -Recurse | Select FullName,Length | Out-String
"select vdisk file=$w\boot.vhd","detach vdisk" | Set-Content "$w\dp2.txt" -Encoding ascii; diskpart /s "$w\dp2.txt" | Select -Last 2
$pac | Wait-Job | Receive-Job
$q = 'C:\msys64\ucrt64\bin'; $env:PATH = "$q;$env:PATH"
foreach ($d in 'hdd','ssd','nvme','usb') { & "$q\qemu-img.exe" create -q -f raw "$w\$d.img" 64M }
# A drive that is failing: 18 replaced sectors, past the limit, and 16 that cannot be read.
$exe = [IO.File]::ReadAllBytes("$q\qemu-system-x86_64.exe"); $l1 = [Text.Encoding]::GetEncoding(28591); $t = $l1.GetString($exe)
function Patch([int[]] $a, [int[]] $b) { $from = [byte[]]($a | % { [BitConverter]::GetBytes($_) }); $to = [byte[]]($b | % { [BitConverter]::GetBytes($_) }); $at = $t.IndexOf($l1.GetString($from), [StringComparison]::Ordinal); "patch at $at"; if ($at -ge 0) { [Array]::Copy($to, 0, $exe, $at, $to.Length) } }
if ($env:FAILING) { Patch @(5,3,0,100,100,0,0,0,0,0,0,36) @(5,3,0,30,30,18,0,0,0,0,0,36); Patch @(12,3,0,100,100,0,0,0,0,0,0,0) @(197,18,0,100,100,16,0,0,0,0,0,0) }
[IO.File]::WriteAllBytes("$q\qemu-test.exe", $exe)
T 'boot'; Copy-Item .github\dev\batt.aml $w
$log = "$w\com1.txt"
$a = @('-machine','q35','-cpu',$env:CPU,'-smp','4','-m','4096','-accel',$env:ACCEL,
 '-drive',"if=pflash,format=raw,readonly=on,file=$($q -replace 'bin$','share\qemu\edk2-x86_64-code.fd')",
 '-drive',"if=none,id=b,format=vpc,file=$w\boot.vhd",'-device','ide-hd,drive=b,bus=ide.0,bootindex=0,serial=BOOT1',
 '-drive',"if=none,id=h,format=raw,file=$w\hdd.img",'-device','ide-hd,drive=h,bus=ide.1,serial=HDD1,rotation_rate=7200,model=TESTHDD',
 '-drive',"if=none,id=s,format=raw,file=$w\ssd.img",'-device','ide-hd,drive=s,bus=ide.2,serial=SSD1,rotation_rate=1,model=TESTSSD',
 '-drive',"if=none,id=n,format=raw,file=$w\nvme.img",'-device','nvme,drive=n,serial=NVME1,id=nv',
 '-device','qemu-xhci','-drive',"if=none,id=u,format=raw,file=$w\usb.img",'-device','usb-storage,drive=u,serial=USB1',
 '-acpitable','file=batt.aml','-vga','std','-display','none','-qmp','tcp:127.0.0.1:4444,server,nowait','-no-reboot')
$p = Start-Process "$q\qemu-test.exe" -ArgumentList ($a | % { if ($_ -match ' ') { "`"$_`"" } else { $_ } }) -PassThru -WorkingDirectory $w -RedirectStandardError "$w\err.txt" -RedirectStandardOutput "$w\qo.txt"
Start-Sleep 3
function Qmp($cmd) { try { $c = New-Object Net.Sockets.TcpClient '127.0.0.1',4444; $s = $c.GetStream(); $r = New-Object IO.StreamReader $s; $wr = New-Object IO.StreamWriter $s; $wr.AutoFlush = $true; $r.ReadLine() | Out-Null
  $wr.WriteLine('{"execute":"qmp_capabilities"}'); $r.ReadLine() | Out-Null; $wr.WriteLine($cmd); $r.ReadLine(); $c.Close() } catch { "qmp: $_" } }
# The drive says it is unreliable: this must reach the findings.
Qmp '{"execute":"qom-set","arguments":{"path":"/machine/peripheral/nv","property":"smart_critical_warning","value":4}}'
$lim = [int]$env:LIMIT; $shots = 0
while (-not $p.HasExited -and $sw.Elapsed.TotalSeconds -lt $lim) {
  Start-Sleep 15
  if (++$shots -lt 16) { Qmp ('{"execute":"screendump","arguments":{"filename":"D:/vm/s.png","format":"png"}}') | Out-Null; Start-Sleep 1
    if (Test-Path "$w\s.png") { Write-Host "@@SHOT vm$shots"; $t = [Convert]::ToBase64String([IO.File]::ReadAllBytes("$w\s.png")); for ($i=0; $i -lt $t.Length; $i+=8000) { Write-Host $t.Substring($i, [math]::Min(8000, $t.Length-$i)) }; Write-Host '@@SHOTEND' } }
}
T "ended, exited $($p.HasExited)"; Get-Content "$w\err.txt" | Select -First 20
if (-not $p.HasExited) { Stop-Process -Id $p.Id; Start-Sleep 2 }
"select vdisk file=$w\boot.vhd","attach vdisk" | Set-Content "$w\dp3.txt" -Encoding ascii; diskpart /s "$w\dp3.txt" | Out-Null; Start-Sleep 5
Get-PSDrive -PSProvider FileSystem | % { foreach ($f in 'plain.txt','out.txt') { if (Test-Path "$($_.Root)$f") { "@@FILE $f"; Get-Content "$($_.Root)$f" -Encoding UTF8 } } }
exit 0
