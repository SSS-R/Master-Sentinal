param([string] $Scene)
. $PSScriptRoot\lib.ps1
$gui = "$pwd\exe\MasterSentinal.exe"; $cli = "$pwd\exe\sentinal.exe"
# The image's first-run privacy questions cover the desktop. They are closed, not answered.
New-Item -Force HKLM:\SOFTWARE\Policies\Microsoft\Windows\OOBE | Out-Null; Set-ItemProperty HKLM:\SOFTWARE\Policies\Microsoft\Windows\OOBE DisablePrivacyExperience 1 -Type DWord
function Clear-Desk { (New-Object -ComObject Shell.Application).MinimizeAll(); Get-Process WWAHost,UserOOBEBroker,CloudExperienceHost*,WindowsTerminal -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 3; Get-Process WindowsTerminal,StartMenuExperienceHost -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 3 }
Clear-Desk
"@@ on the desktop: $((Get-Process -Id ([P]::At(500,300))).Name); $((Get-Process | ? { $_.Name -match 'OOBE|Experience|WWA|FrameHost' }).Name -join ' ')"
if ($Scene -ne 'look') { try { Set-DisplayResolution -Width 1280 -Height 1024 -Force } catch { } }
if ($Scene -eq 'events') {
  # Real records through Windows' own logging, the way drivers write them.
  function Put($source, $code, $type, [string[]] $text) {
    try { [Diagnostics.EventLog]::WriteEvent($source, (New-Object Diagnostics.EventInstance ([long]($code -band 0xFFFFFFFFL)), 0, $type), $text); "put $source $code" } catch { "put $source failed: $_" } }
  Put 'disk' 0xC0040007 Error @('\Device\Harddisk0\DR0')
  Put 'disk' 0x80040099 Warning @('\Device\Harddisk1\DR1','0x1','0x2')
  Put 'storahci' 0x80040081 Warning @('\Device\RaidPort0')
  Put 'Display' 0x80001005 Warning @('nvlddmkm','')
  Put 'BugCheck' 0x400003E9 Error @('0x00000124 (0x0000000000000000, 0xffff, 0x0, 0x0)','C:\Windows\MEMORY.DMP','abc')
  Put 'Microsoft-Windows-WER-SystemErrorReporting' 0x400003E9 Error @('0x0000007a (0x1, 0x2, 0x3, 0x4)','C:\Windows\MEMORY.DMP','abc')
  $kp = (Get-WinEvent -ListProvider Microsoft-Windows-Kernel-Power).Events | ? Id -eq 41 | Sort Version | Select -Last 1
  $names = ([xml]$kp.Template).template.data; "@@KP41 v$($kp.Version): $(($names | % { $_.name + ':' + $_.inType }) -join ' ')"
  $payload = @($names | % { if ($_.inType -match 'Boolean') { $false } elseif ($_.inType -match 'UInt8') { [byte]0 } elseif ($_.inType -match 'UInt64|HexInt64') { [uint64]0 } elseif ($_.inType -match 'FILETIME') { [datetime]::FromFileTime(0) } else { [uint32]0 } })
  try { New-WinEvent -ProviderName Microsoft-Windows-Kernel-Power -Id 41 -Version $kp.Version -Payload $payload -ErrorAction Stop; 'put 41' } catch { "41 failed: $_" }
  $wer = (Get-WinEvent -ListProvider Microsoft-Windows-WER-SystemErrorReporting).Events | Select -First 3; "@@WER " + ($wer | % { "$($_.Id) $($_.Template)" })
  1..3 | % { Start-Process powershell -ArgumentList '-NoProfile','-Command','[Environment]::FailFast(1)' -WindowStyle Hidden -Wait }
  Start-Sleep 4
  Get-WinEvent -LogName System -MaxEvents 12 | ? { $_.ProviderName -match 'disk|storahci|Display|WER|BugCheck|Kernel-Power' } | % { $_.ToXml() }
  & $cli --json --names | Out-File j.json -Encoding utf8; $j = Get-Content j.json -Raw | ConvertFrom-Json
  '@@CRASHES'; $j.snapshot.deep.crashes | ConvertTo-Json -Depth 8
  '@@FINDINGS'; $j.diagnosis.findings | % { "[$($_.severity)] $($_.title)"; $_.evidence | % { "   - $_" } }
  '@@BOOT'; $j.snapshot.deep.startup.boot | ConvertTo-Json -Depth 5; '@@DRIVES'; $j.snapshot.deep.drives | ConvertTo-Json -Depth 8; '@@SEC'; $j.snapshot.deep.security | ConvertTo-Json -Depth 6; '@@LIVE'; $j.snapshot.live.gpus | ConvertTo-Json; $j.snapshot.deep.displays | ConvertTo-Json -Depth 5; $j.snapshot.deep.updates.history.value | Select -First 6 | ConvertTo-Json
  StartNormal $gui; Front; Shot 'w11-overview'; Click 'Crashes'; Shot 'w11-crashes'; Click 'Drives'; Shot 'w11-drives'; Click 'Security'; Shot 'w11-security'
}
if ($Scene -eq 'look') {
  Start-Process $gui; Start-Sleep 6; $r = [Windows.Automation.AutomationElement]::FromHandle((App).MainWindowHandle).Current.BoundingRectangle; "@@ first window $r on a screen of $([Windows.Forms.Screen]::PrimaryScreen.WorkingArea)"; Shot 'first' 1280 1024; Stop-Process -Name MasterSentinal; Start-Sleep 1
  & $cli; "exit $LASTEXITCODE"; StartNormal $gui; Front; Shot 'w10-overview' 1280 1024; foreach ($page in 'Live','Hardware') { Click $page; Start-Sleep 2; Shot "w10-$page" }; Click 'Settings'; Click 'Keep watching after I close the window, and warn me about new problems'; Shot 'w10-Settings'; (App).CloseMainWindow() | Out-Null; Start-Sleep 5; Elev; Shot 'w10-tray' 1280 1024; Stop-Process -Name MasterSentinal; Remove-Item $env:APPDATA\MasterSentinal -Recurse; $env:PART = 'mem'; $Scene = 'repair'
}
if ($Scene -eq 'uac') {
  # A second administrator, who starts programs with normal rights as on a home PC. Exists only on this throwaway machine.
  $pw = ConvertTo-SecureString ([guid]::NewGuid().ToString() + 'aA1!') -AsPlainText -Force
  New-LocalUser tester -Password $pw | Out-Null; Add-LocalGroupMember Administrators tester
  Start-Process $gui -Credential (New-Object Management.Automation.PSCredential tester, $pw) -WorkingDirectory C:\; Start-Sleep 25; Front; '@@BEFORE'; Elev; Shot 'uac-before'
  Click 'Repair'; Click 'Restart as administrator'; Start-Sleep 12; '@@AFTER'; Elev; Front; Click 'Repair'; Shot 'uac-after'
  '@@ NORMAL START WHILE ELEVATED RUNS'; Click 'Settings'; Click 'Keep watching after I close the window, and warn me about new problems'; (App).CloseMainWindow() | Out-Null; Start-Sleep 3; Shot 'uac-closed'
  Start-Process $gui -Credential (New-Object Management.Automation.PSCredential tester, $pw) -WorkingDirectory C:\; Start-Sleep 8; Elev; Shot 'uac-reopened'
}
if ($Scene -eq 'admin') {
  runas /trustlevel:0x20000 $gui; Start-Sleep 9; Front; "@@BEFORE"; Elev; Shot 'adm-before'
  Click 'Repair'; Click 'Restart as administrator'; Start-Sleep 8; "@@AFTER"; Elev
  Front; Click 'Repair'; Shot 'adm-after'
  '@@SECOND START WHILE ELEVATED'; [W]::MoveWindow((App).MainWindowHandle,0,0,1096,776,$true) | Out-Null
  Click 'Settings'; Click 'Keep watching after I close the window, and warn me about new problems'; Click 'Also start with Windows, without opening the window'; Shot 'adm-settings'
  Get-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Run | Out-String -Width 300
  (App).CloseMainWindow() | Out-Null; Start-Sleep 4; Elev
  StartNormal $gui; Elev; Shot 'adm-reopened' 1280 1024
  Stop-Process -Name MasterSentinal; Start-Sleep 1
  '@@SIGN-IN START'; StartNormal $gui '--background'; Start-Sleep 20; Elev; $p = App; $m = (Get-CimInstance Win32_PerfRawData_PerfProc_Process | ? { $_.IDProcess -eq $p.Id }).WorkingSetPrivate; "private MB $([math]::Round($m/1MB,1))"; Shot 'adm-background' 1280 1024
  StartNormal $gui; Elev; Front; Click 'Settings'; Shot 'adm-opened'
  Click 'Keep watching after I close the window, and warn me about new problems'; '@@RUN KEY AFTER OFF'; Get-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Run | Out-String -Width 300
  (App).CloseMainWindow() | Out-Null; Start-Sleep 3; "@@closed: $(-not (App))"
}
if ($Scene -eq 'warn') {
  Set-Date (Get-Date).AddHours(3) | Out-Null; Stop-Process -Name explorer -Force; Start-Sleep 12; if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer; Start-Sleep 8 }
  Clear-Desk
  $s = 0; [Q]::SHQueryUserNotificationState([ref]$s) | Out-Null; "@@ notification state $s"
  Add-Type -Namespace K -Name B -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);'
  function Centre { foreach ($k in @(0x5B,0),@(0x4E,0),@(0x4E,2),@(0x5B,2)) { [K.B]::keybd_event($k[0],0,$k[1],[UIntPtr]::Zero) }; Start-Sleep 3 }
  Centre; Shot 'dnd-on' 1280 1024; [Windows.Forms.Cursor]::Position = New-Object Drawing.Point 913,33; Start-Sleep -Milliseconds 200; [W]::mouse_event(2,0,0,0,[IntPtr]::Zero); [W]::mouse_event(4,0,0,0,[IntPtr]::Zero); Start-Sleep 2; Shot 'dnd-off' 1280 1024; Centre; Clear-Desk
  StartNormal $gui; Front; Click 'Settings'; Click 'Keep watching after I close the window, and warn me about new problems'; Start-Sleep 8; Shot 'warn-set'
  (App).CloseMainWindow() | Out-Null; Start-Sleep 5; Elev
  $free = (Get-PSDrive C).Free; fsutil file createnew C:\fill.bin ($free - 9GB); "C: free $([int]((Get-PSDrive C).Free/1GB)) GB"
  1..4 | % { Start-Sleep 5; Shot "warn$_" 1280 1024 }
  Centre; Shot 'warn-centre' 1280 1024; Centre
  Remove-Item C:\fill.bin
  [Q]::SHQueryUserNotificationState([ref]$s) | Out-Null; "@@ notification state $s"
}
if ($Scene -eq 'repair') {
  Start-Process $gui; Start-Sleep 8; Front; Click 'Repair'
  $root = [Windows.Automation.AutomationElement]::FromHandle((App).MainWindowHandle)
  function Press($name, $n) { $all = @($root.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | ? { $_.Current.Name -eq $name }); "buttons '$name': $($all.Count)"; if (-not $all.Count) { return }; $r = $all[$n].Current.BoundingRectangle; if (-not (Hit ([int]($r.X + 20)) ([int]($r.Y + $r.Height/2)))) { return }
    [Windows.Forms.Cursor]::Position = New-Object Drawing.Point ([int]($r.X + 20)), ([int]($r.Y + $r.Height/2)); Start-Sleep -Milliseconds 100; [W]::mouse_event(2,0,0,0,[IntPtr]::Zero); Start-Sleep -Milliseconds 60; [W]::mouse_event(4,0,0,0,[IntPtr]::Zero); Start-Sleep 1 }
  function Wait-Tool($n) { for ($i = 0; $i -lt 90 -and (Get-Process $n -ErrorAction SilentlyContinue); $i++) { Start-Sleep 10 }; Start-Sleep 3; Write-Host "@@ $n ended $(Get-Date -Format T)" }
  $e = ([char]0x2026).ToString()
  if ($env:PART -eq 'dism') { Press "Repair$e" 0; Press 'Repair' -1; Start-Sleep 5; Wait-Tool 'Dism'; Shot 'rep-dism' }
  if ($env:PART -eq 'sfc') { Press "Repair$e" 1; Press 'Repair' -1; Start-Sleep 5; Wait-Tool 'sfc'; Shot 'rep-sfc' }
  if ($env:PART -match 'more|mem') {
    [Windows.Forms.Cursor]::Position = New-Object Drawing.Point 600,500; 1..30 | % { [W]::mouse_event(0x800,0,0,[uint32]4294967176,[IntPtr]::Zero); Start-Sleep -Milliseconds 30 }; Start-Sleep 1; Shot 'rep-more'
    Press "Open$e" 0; Shot 'rep-mem-ask'; Press 'Open' -1; Start-Sleep 5; Shot 'rep-memtest' 1280 1024; Get-Process mdsched,verifier* -ErrorAction SilentlyContinue | Stop-Process
  }
}
if (-not (App)) { '@@ app not running' }
Get-WinEvent -FilterHashtable @{LogName='Application'; ProviderName='Application Error'} -ErrorAction SilentlyContinue | ? { $_.Message -match 'entinal' } | Select -First 3 | Format-List | Out-String | Write-Host
Stop-Process -Name MasterSentinal -ErrorAction SilentlyContinue
exit 0
