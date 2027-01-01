# Contributing

You need [Rust](https://rustup.rs) and, on Windows, the Visual Studio C++
build tools.

```powershell
cargo run --release -p sentinal-app     # the window
cargo run --release -p sentinal-cli     # the command line
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt
```

| Folder | What it holds |
| --- | --- |
| `crates/core` | What readings mean: rules, parsers, reports, history. No Windows code, so its tests run anywhere |
| `crates/win` | Reads the PC and runs Windows' tools |
| `crates/app` | The window. The screens are in `ui/`, written in [Slint](https://slint.dev) |
| `crates/cli` | `sentinal.exe` |

The screens can be worked on without Windows.
`cargo run -p sentinal-app --example screens -- some-folder` draws every page
with a made-up PC.

`tests/virtual-pc` starts Windows in a virtual PC with failing drives and a worn
battery, and checks that `sentinal.exe` names them. Each pull request that
changes the code runs it.

## Rules for checks

- A problem needs a value that was read and is bad. "Could not read it" is
  never a problem and never an all-clear.
- Every problem shows its evidence and says what to do.
- Do not claim more than the value proves.
- Each new rule gets a test for when it speaks and one for when it stays quiet.
- No PowerShell, no kernel driver, no connection that the user did not ask for.

A wrong reading is the most useful bug report. Overview, **Copy as text** gives
you a report without names or serial numbers.
