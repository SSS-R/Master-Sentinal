param([string] $Scene)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type @"
using System; using System.Runtime.InteropServices;
public class W { [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h,int x,int y,int w,int t,bool r);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern void mouse_event(uint f,uint x,uint y,uint d,IntPtr e); }
"@
function Send64($label, $bytes) {
  Write-Host "@@SHOT $label"
  $t = [Convert]::ToBase64String($bytes); for ($i=0; $i -lt $t.Length; $i+=8000) { Write-Host $t.Substring($i, [math]::Min(8000, $t.Length-$i)) }
  Write-Host "@@SHOTEND"
}
function Shot($label, $w = 1100, $h = 780) {
  $b = New-Object Drawing.Bitmap $w, $h
  $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0,0,0,0,$b.Size)
  $m = New-Object IO.MemoryStream; $b.Save($m, [Drawing.Imaging.ImageFormat]::Png)
  Send64 $label $m.ToArray()
}
function App { Get-Process MasterSentinal -ErrorAction SilentlyContinue }
function Click($name) {
  $root = [Windows.Automation.AutomationElement]::FromHandle((App).MainWindowHandle)
  $e = $root.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | ? { $_.Current.Name -eq $name -or $_.Current.Name -like "$name, *" } | Select -First 1
  if (-not $e) { Write-Host "NOT FOUND: $name"; return }
  $r = $e.Current.BoundingRectangle
  [Windows.Forms.Cursor]::Position = New-Object Drawing.Point ([int]($r.X + [math]::Min(20, $r.Width/2))), ([int]($r.Y + $r.Height/2))
  Start-Sleep -Milliseconds 100
  [W]::mouse_event(2,0,0,0,[IntPtr]::Zero); Start-Sleep -Milliseconds 60; [W]::mouse_event(4,0,0,0,[IntPtr]::Zero)
  Start-Sleep 1
}
function Mem($label) { $p = App; $w = (Get-CimInstance Win32_PerfRawData_PerfProc_Process | ? { $_.IDProcess -eq $p.Id }).WorkingSetPrivate; Write-Host "@@MEM $label $([math]::Round($w/1MB,1)) MB, handles $($p.HandleCount), threads $($p.Threads.Count)" }
if ($Scene -eq 'pics') {
  ./target/release/screens.exe pics
  foreach ($f in 'overview-light','drives-dark','crashes-light') { Send64 $f ([IO.File]::ReadAllBytes("$pwd\pics\$f.png")) }
  exit 0
}
try { Set-DisplayResolution -Width 1280 -Height 1024 -Force } catch { }
if ($Scene -eq 'user') {
  runas /trustlevel:0x20000 "cmd /c $pwd\target\release\sentinal.exe > $pwd\out.txt 2>&1"; Start-Sleep 12
  Write-Host "@@CLI"; Get-Content out.txt -Encoding UTF8 | Write-Host; Write-Host "@@CLIEND"
  runas /trustlevel:0x20000 "$pwd\target\release\MasterSentinal.exe"
} else { Start-Process target\release\MasterSentinal.exe }
Start-Sleep 12
$h = (App).MainWindowHandle
[W]::MoveWindow($h,0,0,1096,776,$true) | Out-Null; [W]::SetForegroundWindow($h) | Out-Null
Start-Sleep 1

if ($Scene -eq 'user') {
  Shot 'user-overview'; foreach ($page in 'Drives','Security','Repair','Startup') { Click $page; Start-Sleep 1; Shot "user-$page" }
}
if ($Scene -eq 'pages') {
  Mem 'overview'
  foreach ($page in 'Live','Security','Startup','History') { Click $page; Start-Sleep 2; Shot $page }
  Click 'Network'; Click 'Test the connection'; Start-Sleep 4; Click 'Measure the speed'; Start-Sleep 22; Shot 'Network'
  foreach ($b in 100000000,50000000,25000000) { curl.exe -s -o NUL -w "@@MEM curl $b %{http_code} %{size_download}`n" "https://speed.cloudflare.com/__down?bytes=$b" | Write-Host }
  Mem 'after pages'
  Click 'Overview'; Click 'Copy as text'; Shot 'copied'
  Write-Host "@@CLIP"; Write-Host (Get-Clipboard -Raw); Write-Host "@@CLIPEND"
  Click 'Save report…'; Start-Sleep 3; Shot 'save'
  [Windows.Forms.SendKeys]::SendWait('{ESC}'); Start-Sleep 1
  Click 'Settings'; Click 'Keep watching after I close the window, and warn me about new problems'; Shot 'Settings'
  (App).CloseMainWindow() | Out-Null; Start-Sleep 8
  Write-Host "@@HIDDEN alive: $([bool](App)) window: $((App).MainWindowHandle)"; Start-Sleep 25; Mem 'hidden'
  Shot 'hidden' 1280 1024
  $busy = 1..4 | % { Start-Process powershell -ArgumentList '-NoProfile','-Command','while($true){}' -WindowStyle Hidden -PassThru }
  Start-Sleep 85; Shot 'warned' 1280 1024; Start-Sleep 6; Shot 'warned2' 1280 1024; $busy | Stop-Process
  Start-Process target\release\MasterSentinal.exe; Start-Sleep 4
  Write-Host "@@SECOND copies: $(@(App).Count) window: $((App).MainWindowHandle)"; Shot 'reopened'
  Get-Content "$env:APPDATA\MasterSentinal\settings.json"; Get-ChildItem "$env:APPDATA\MasterSentinal" | Out-String | Write-Host
  Get-Content "$env:APPDATA\MasterSentinal\load.jsonl" | Select -Last 2
  ./target/release/screens.exe pics
  foreach ($f in 'overview-light','drives-dark','crashes-light') { Send64 $f ([IO.File]::ReadAllBytes("$pwd\pics\$f.png")) }
}
if ($Scene -eq 'tools') {
  Click 'Repair'; Click 'Repair…'; Shot 'dialog'; Click 'Cancel'
  Click 'Run all three'; Start-Sleep 20; Shot 'tool-running'
  (App).CloseMainWindow() | Out-Null; Start-Sleep 1; Shot 'close-refused'
  for ($i = 0; $i -lt 60 -and (Get-Process Dism, sfc, powercfg -ErrorAction SilentlyContinue); $i++) { Start-Sleep 10 }
  Start-Sleep 25
  for ($i = 0; $i -lt 60 -and (Get-Process Dism, sfc, powercfg -ErrorAction SilentlyContinue); $i++) { Start-Sleep 10 }
  Start-Sleep 5; Shot 'tools-done'
}
if (-not (App)) { Write-Host "@@EXITED" }
Get-WinEvent -FilterHashtable @{LogName='Application'; ProviderName='Application Error'} -ErrorAction SilentlyContinue | Select -First 3 | Format-List | Out-String | Write-Host
Stop-Process -Name MasterSentinal -ErrorAction SilentlyContinue
