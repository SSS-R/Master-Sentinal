Add-Type @"
using System; using System.Runtime.InteropServices;
public class Q { [DllImport("shell32.dll")] public static extern int SHQueryUserNotificationState(out int s); }
"@
$s = 0; [Q]::SHQueryUserNotificationState([ref]$s) | Out-Null; "@@ notification state $s (5 = accepts)"
$v = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'; "@@ $($v.ProductName) $($v.DisplayVersion) $($v.CurrentBuildNumber).$($v.UBR) $($v.EditionID) $env:PROCESSOR_ARCHITECTURE cores $env:NUMBER_OF_PROCESSORS"
"@@ explorer: $([bool](Get-Process explorer -ErrorAction SilentlyContinue)) session $((Get-Process -Id $PID).SessionId) LUA $((Get-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System).EnableLUA) prompt $((Get-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System).ConsentPromptBehaviorAdmin)"
"@@ toast settings"; Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings' -ErrorAction SilentlyContinue | Format-List | Out-String
Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\PushNotifications','HKLM:\SOFTWARE\Policies\Microsoft\Windows\Explorer','HKCU:\SOFTWARE\Policies\Microsoft\Windows\Explorer' -ErrorAction SilentlyContinue | Format-List | Out-String
"@@ recovery"; reagentc /info; Get-ChildItem -Force C:\Windows\System32\Recovery, C:\Recovery -Recurse -ErrorAction SilentlyContinue | Out-String
Get-Partition | Out-String; Get-Volume | Out-String
Get-ChildItem C:\Windows\Boot\DVD -Recurse -ErrorAction SilentlyContinue | Out-String -Width 200
Get-ChildItem C:\Windows\Boot\PCAT,C:\Windows\Boot\EFI\*.efi -ErrorAction SilentlyContinue | Select Name | Out-String
"@@ virt"; (Get-CimInstance Win32_ComputerSystem).HypervisorPresent; Get-CimInstance Win32_Processor | Select Name,VirtualizationFirmwareEnabled,VMMonitorModeExtensions | Out-String
Get-WindowsOptionalFeature -Online | ? FeatureName -match 'Hyper|VirtualMachine' | Select FeatureName,State | Out-String
Get-PhysicalDisk | Select DeviceId,FriendlyName,BusType,MediaType | Out-String
if (Test-Path C:\msys64) { C:\msys64\usr\bin\pacman.exe -Sy | Out-Null; C:\msys64\usr\bin\pacman.exe -Ss qemu | Out-String }
"@@ cli"; $ErrorActionPreference='Continue'
$env:GH_TOKEN = $env:TOKEN; gh run download 53055297946 -n windows-x64 -D exe -R SSS-R/Master-Sentinal; Get-ChildItem exe -Recurse | Select FullName | Out-String -Width 200
$cli = (Get-ChildItem exe -Recurse -Filter sentinal.exe).FullName; & $cli; "exit $LASTEXITCODE"; & $cli --markdown
