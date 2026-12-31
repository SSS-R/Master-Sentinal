# Decisions

Why version 2 is built the way it is, and what was left out. Looked up in
December 2026.

## Who it is for

Someone whose PC crashes, slows down or acts up, and the friend or forum that
helps them. They want to know what is wrong, how sure that is, and what to do.

Good tools exist for parts of this: HWiNFO for sensors, CrystalDiskInfo for
drives, WhoCrashed and BlueScreenView for blue screens, Reliability Monitor
for the history. Each shows its own data and leaves the reading to you. This
app reads the same sources, says what they mean together, and shows the
evidence for each statement.

## What it will not do

- **No health score.** A number between 0 and 100 looks exact and means
  nothing. Microsoft also lists
  [exaggerated claims about a device's health](https://learn.microsoft.com/en-us/defender-xdr/criteria)
  as a mark of unwanted software. The app counts what it found.
- **No all-clear.** "No problems found" always comes with how many checks had
  a result. A drive gets "no warning signs in the values it reports", because
  drives also die without warning.
- **No cleaner, no tweaks, no driver downloads.**
- **No CPU temperature, fan speed or voltage.** Windows offers no way to read
  them without a kernel driver. The driver that most free tools share, WinRing0,
  has a known hole, and
  [Defender now flags it](https://support.microsoft.com/en-us/windows/security/threat-malware-protection/microsoft-defender-antivirus-alert-vulnerabledriver-winnt-winring0).
  A tool that checks security should not open that door. GPU and drive
  temperatures come from interfaces that need no driver.
- **No advertising, accounts or telemetry.** [SECURITY.md](../SECURITY.md)
  lists every connection the app can make.

## Rust, and which window toolkit

The Python version shipped a whole Python runtime, asked PowerShell for most
readings and needed administrator rights to open at all. Rust gives one
native exe with direct access to the same Windows interfaces.

A [comparison of the same small app in several toolkits](https://github.com/HeyVasily/rust-desktop-comparison)
on Windows measured this much private memory:

| Toolkit | Memory |
| --- | --- |
| **Slint** | 9 MB |
| Qt | 15 MB |
| egui | 27 MB |
| GTK 4 | 33 MB |
| Tauri | 116 MB |

Slint also has accessible controls for screen readers and follows Windows'
light and dark mode. This app draws with Slint's software renderer. It needs
no graphics driver, which matters in a tool that people open when their
graphics driver is broken.

Slint's royalty-free licence asks for its badge in the app; it is under
Settings.

## Where the readings come from

| Reading | Source |
| --- | --- |
| Processor, memory, programs | `NtQuerySystemInformation`, one call for all programs |
| Graphics card load, memory, temperature | `D3DKMTQueryStatistics` and `D3DKMTQueryAdapterInfo` |
| NVMe health | the drive's own log page, through `IOCTL_STORAGE_QUERY_PROPERTY` |
| SATA health | SMART data, through `SMART_RCV_DRIVE_DATA` |
| Crashes, drive errors, start-up time | the Windows event logs |
| Memory modules | the SMBIOS table |
| Antivirus, firewall, BitLocker, updates | Windows Security Center, the firewall and update COM interfaces, WMI for Defender |

An earlier plan was to bundle `smartctl`. Reading the drives directly avoids
a second program, its GPL terms and its effect on virus scanners. The price is
that drives behind some RAID controllers and USB adapters cannot be read, and
the app says so for each of them.

## What happened to the features of version 1

| Version 1 | Version 2 |
| --- | --- |
| Dashboard, processor, memory, graphics, network speed | Overview and Live |
| Health overview with a score | Findings with evidence, no score |
| Storage status from Windows | Drives, with the drives' own values and what they mean |
| Security, updates, pending restart | Security |
| Startup apps, open file location | Startup. It now sees which ones are switched off, and which point to a program that is gone |
| Full scan with three presets | Repair. Three checks that only look, separate from the repairs |
| Memory test result | Crashes |
| Trends | History: 72 hours of load, and what changed on the PC |
| Speed test | Network |
| CSV, HTML and JSON export | The same, plus text for a forum post. Names and serial numbers are removed unless you ask |
| Alerts | Warnings from the notification area, when you switch that on |
| Driver Verifier, Memory Diagnostic, battery report | Repair, under More tools |

Left out: the scan presets (they mixed looking with repairing), the second
"quick" disk check (the same command with a flag), the zip bundle (one JSON
report holds the same), the automatic report after each scan (it filled
Documents), and the app's own log file.
