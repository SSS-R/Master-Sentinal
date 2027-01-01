# Security

## Report a vulnerability

Use [a private report on GitHub](https://github.com/SSS-R/Master-Sentinal/security/advisories/new).
Please do not open a public issue for it.

## What the app can do on your PC

It starts with normal rights. Some checks need more, and the app names them.
"Restart as administrator" asks Windows, and Windows asks you.

| What | Rights | Changes something |
| --- | --- | --- |
| All pages except Repair | normal | no |
| SATA drive health, start-up times | administrator | no |
| Image check, file check, power use check | administrator | no |
| Repair the Windows image, repair Windows files, disk check | administrator | yes, after you confirm |
| Memory test, Driver Verifier | administrator | opens Windows' own tool, which asks again |

There is no kernel driver, no service and no scheduled task. If you tick "Also
start with Windows" under Settings, the app adds itself to your startup apps,
in the registry under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
Unticking it takes the entry out again.

## Connections

The app sends nothing on its own. No telemetry, no update check.

| When you press | It contacts |
| --- | --- |
| Test the connection | your router, `1.1.1.1` on port 443, and a lookup of `one.one.one.one` |
| Measure the speed | `speed.cloudflare.com` over HTTPS |
| Repair the Windows image | Windows Update, by Windows' own DISM |
| A link under Settings | GitHub, in your browser |

## Files

Everything is in `%APPDATA%\MasterSentinal`: settings, three days of load,
drive error counters, the list of programs and drivers it compares with, and
what changed. Settings has a button that deletes the history. Reports go only
where you save them. They leave out your user name, PC name and serial numbers
unless you switch that on.

## Threats considered

| Threat | Answer |
| --- | --- |
| Another program makes the app run something as administrator | Commands are fixed in the source and start by full path from System32, without a shell. The only variable part is a drive letter, which is checked |
| A planted DLL next to the exe in Downloads | The exe loads system libraries from System32 only |
| A trap at the path where a tool writes its report | The file name is random for each run |
| Text from the PC (event logs, program names) ends up as code in a report | HTML reports escape everything and contain no scripts; CSV cells cannot start a formula |
| A browser opened from the elevated app inherits its rights | Links open through Explorer, which has normal rights |
| Private details in a report posted online | Removed by default, with tests |
| A damaged settings or history file | Falls back to defaults; bad lines are skipped |
| A changed or faulty dependency | `Cargo.lock` is committed, CI builds with `--locked`, and `cargo audit` runs on every change. It knows of no holes in what is used; it lists chrono, which Slint uses too, as no longer maintained |
| A changed release file | Releases are built by GitHub Actions, with SHA-256 sums and a build attestation |

Not covered: the exe is not signed yet, so Windows SmartScreen warns about it.
Someone who already controls your account can read the app's files, as they
can read all your others.
