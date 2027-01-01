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
Add-Type @"
using System; using System.Runtime.InteropServices;
public class P { [StructLayout(LayoutKind.Sequential)] public struct Pt { public int x, y; }
[DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Pt p); [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out int id);
public static int At(int x, int y) { int id; var p = new Pt(); p.x = x; p.y = y; GetWindowThreadProcessId(WindowFromPoint(p), out id); return id; } }
"@
# Clicks only when the app itself is under the mouse.
function Hit($x, $y) { $on = Get-Process -Id ([P]::At($x, $y)) -ErrorAction SilentlyContinue; if ($on.Name -ne 'MasterSentinal') { Write-Host "@@ not clicked, $($on.Name) is there"; return $false }; $true }
function App { Get-Process MasterSentinal -ErrorAction SilentlyContinue }
function Click($name) {
  $root = [Windows.Automation.AutomationElement]::FromHandle((App).MainWindowHandle)
  $e = $root.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | ? { $_.Current.Name -eq $name -or $_.Current.Name -like "$name, *" } | Select -First 1
  if (-not $e) { Write-Host "NOT FOUND: $name"; return }
  $r = $e.Current.BoundingRectangle
  $x = [int]($r.X + [math]::Min(20, $r.Width/2)); $y = [int]($r.Y + $r.Height/2); if (-not (Hit $x $y)) { return }
  [Windows.Forms.Cursor]::Position = New-Object Drawing.Point $x, $y
  Start-Sleep -Milliseconds 100
  [W]::mouse_event(2,0,0,0,[IntPtr]::Zero); Start-Sleep -Milliseconds 60; [W]::mouse_event(4,0,0,0,[IntPtr]::Zero)
  Start-Sleep 1
}
function Mem($label) { $p = App; $w = (Get-CimInstance Win32_PerfRawData_PerfProc_Process | ? { $_.IDProcess -eq $p.Id }).WorkingSetPrivate; Write-Host "@@MEM $label $([math]::Round($w/1MB,1)) MB, handles $($p.HandleCount), threads $($p.Threads.Count)" }
function Front { $h = (App).MainWindowHandle; [W]::MoveWindow($h,0,0,1096,776,$true) | Out-Null; [W]::SetForegroundWindow($h) | Out-Null; Start-Sleep 1 }
function Names { $root = [Windows.Automation.AutomationElement]::FromHandle((App).MainWindowHandle); ($root.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | % { $_.Current.Name } | ? { $_ }) -join "`n" }
Add-Type @"
using System; using System.Runtime.InteropServices;
public class Q { [DllImport("shell32.dll")] public static extern int SHQueryUserNotificationState(out int s);
[DllImport("advapi32.dll")] static extern bool OpenProcessToken(IntPtr p, uint a, out IntPtr t); [DllImport("advapi32.dll")] static extern bool GetTokenInformation(IntPtr t,int c,out int v,int l,out int r);
[DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint a,bool i,int id);
public static int Elevated(int id) { IntPtr t; int v, r; var p = OpenProcess(0x1000,false,id); if (!OpenProcessToken(p,8,out t)) return -1; GetTokenInformation(t,20,out v,4,out r); return v; } }
"@
function Elev { foreach ($p in @(App)) { "pid $($p.Id) elevated $([Q]::Elevated($p.Id)) window $($p.MainWindowHandle)" } }
# Starts a program the way a normal click does, without administrator rights.
function StartNormal($path, $arguments) {
  $act = if ($arguments) { New-ScheduledTaskAction -Execute $path -Argument $arguments } else { New-ScheduledTaskAction -Execute $path }
  $script:n++; $t = "t$script:n"; Register-ScheduledTask -TaskName $t -Force -Action $act -Principal (New-ScheduledTaskPrincipal -UserId "$env:USERDOMAIN\$env:USERNAME" -LogonType Interactive -RunLevel Limited) -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries) | Out-Null
  Start-ScheduledTask $t; Start-Sleep 6
}
