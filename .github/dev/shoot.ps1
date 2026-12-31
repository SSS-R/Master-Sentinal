Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type @"
using System; using System.Runtime.InteropServices;
public class W { [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h,int x,int y,int w,int t,bool r);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); }
"@
function Shot($label) {
  $b = New-Object Drawing.Bitmap 1100, 780
  $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0,0,0,0,$b.Size)
  $m = New-Object IO.MemoryStream; $b.Save($m, [Drawing.Imaging.ImageFormat]::Png)
  Write-Host "@@SHOT $label"
  $t = [Convert]::ToBase64String($m.ToArray()); for ($i=0; $i -lt $t.Length; $i+=8000) { Write-Host $t.Substring($i, [math]::Min(8000, $t.Length-$i)) }
  Write-Host "@@SHOTEND"
}
Start-Process target\release\MasterSentinal.exe
Start-Sleep 12
$p = Get-Process MasterSentinal
$h = $p.MainWindowHandle
[W]::MoveWindow($h,0,0,1096,776,$true) | Out-Null; [W]::SetForegroundWindow($h) | Out-Null
Start-Sleep 2
$root = [Windows.Automation.AutomationElement]::FromHandle($h)
$all = $root.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition)
Write-Host "UIA elements: $($all.Count)"; $all | Select -First 14 | % { Write-Host "  $($_.Current.ControlType.ProgrammaticName) '$($_.Current.Name)'" }
Shot 'overview'
foreach ($page in $env:PAGES -split ' ') {
  $e = $all | ? { $_.Current.Name -eq $page -or $_.Current.Name -like "$page, *" } | Select -First 1
  if (-not $e) { Write-Host "no $page"; continue }
  $r = $e.Current.BoundingRectangle
  [Windows.Forms.Cursor]::Position = New-Object Drawing.Point ([int]($r.X + 20)), ([int]($r.Y + 10))
  try { $e.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke() } catch { Write-Host "invoke $page : $_"; try { $e.GetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern).Select() } catch { Write-Host "select $page : $_" } }
  Start-Sleep 3
  Shot $page
}
if ($p.HasExited) { Write-Host "EXITED $($p.ExitCode)" }
Stop-Process -Name MasterSentinal -ErrorAction SilentlyContinue
