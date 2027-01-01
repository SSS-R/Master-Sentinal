# Master Sentinal

Finds out what is wrong with a Windows PC, shows the evidence, and says what to do about it.

![Overview: a list of problems, each with its evidence and a next step](docs/screenshots/overview-light.png)

*The screenshots show a made-up PC.*

It reads the things that Windows and the hardware already know and hardly
anyone looks at: crash records, the drives' own error counters, event logs,
security settings. Then it puts them together. "Blue screen
KERNEL_DATA_INPAGE_ERROR", "16 pending sectors" and "drive 1 logged 14 errors"
become *this drive is failing, back it up now*.

- **Crashes.** Blue screens, sudden power-offs, graphics resets and drive
  errors of the last 30 days, in plain words.
- **Drives.** NVMe health and SATA SMART values with their meaning, and a
  warning when an error counter rises.
- **What changed.** Drivers, programs, startup apps, BIOS and Windows, beside
  the crashes, so you can see what came first.
- **72 hours of load,** with the program that was busiest in each minute.
- **Security, updates, startup, network, hardware.**
- **Repair.** Windows' own check and repair tools, with their answers
  translated. Looking and repairing are separate, and every repair asks first.
- **Reports to share.** Copy one into a forum post. Names and serial numbers
  are removed.

It makes no connection until you press a button that says so, has no telemetry
and no ads, and does not install a driver or a service. It gives no health
score either; [docs/decisions.md](docs/decisions.md) says why.

| | |
| --- | --- |
| ![Drives page](docs/screenshots/drives-dark.png) | ![Crashes page](docs/screenshots/crashes-light.png) |

## Get it

> Version 2 is a beta and has no release yet. Until then, each
> [CI run](https://github.com/SSS-R/Master-Sentinal/actions/workflows/ci.yml)
> has the exes under Artifacts, for anyone signed in to GitHub. Graphics card
> readings are the one part that has not met real hardware yet.

Download `MasterSentinal.exe` from
[Releases](https://github.com/SSS-R/Master-Sentinal/releases) and start it.
There is no installer. It needs Windows 10 or 11, 64-bit.

The exe is not signed yet, so SmartScreen asks before the first start. You can
compare its SHA-256 sum with the one on the release page.

`sentinal.exe` prints the same diagnosis in a terminal. `sentinal --help` lists
its formats and exit codes.

## How light it is

| | Version 1.3 (Python) | Version 2 |
| --- | --- | --- |
| Memory | 38.8 MB | 8.9 MB |
| Processor, idle, of one thread | 5.3% | 0.2% |
| Start | 6.7 s | 0.2 s |
| Exe | 21.6 MB | 10.9 MB |

Measured with [scripts/measure.ps1](scripts/measure.ps1) on the same GitHub
Actions machine (Windows Server 2025), one after the other. Memory is the
private working set, which Task Manager calls Memory, after 45 seconds on the
first page. Processor time is over the minute after that. Start is the median
of five starts in a row, until the window shows its content.

## What it cannot do

- Read CPU temperature or fan speeds. That needs a kernel driver.
- Read drives behind most USB adapters and some RAID controllers.
- Prove a cause. A stop code or an error counter narrows the search.

Each check without a result says why it has none.

## Build it

```powershell
cargo build --release
```

[CONTRIBUTING.md](CONTRIBUTING.md) has the rest, and
[SECURITY.md](SECURITY.md) lists the rights, connections and files the app uses.

## Licence

[MIT](LICENSE). The window is made with [Slint](https://slint.dev), under its
royalty-free licence.
