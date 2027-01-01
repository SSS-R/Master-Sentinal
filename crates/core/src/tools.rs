//! The Windows tools that the Repair page can run, and how to read their
//! answers.
//!
//! Commands are fixed here. Nothing the user types and nothing read from the
//! PC ever becomes part of a command line, except a drive letter that
//! [`volume_argument`] has checked.

use crate::lookup;
use crate::power_report;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    ImageCheck,
    FileCheck,
    PowerCheck,
    ImageRepair,
    FileRepair,
    DiskCheck,
    BatteryReport,
    MemoryTest,
    DriverVerifier,
}

pub struct ToolInfo {
    pub name: &'static str,
    pub purpose: &'static str,
    /// What it alters on the PC. `None` means that it only reads.
    pub changes: Option<&'static str>,
    pub duration: &'static str,
    pub needs_admin: bool,
    /// File name inside System32.
    pub program: &'static str,
    pub arguments: &'static [&'static str],
    pub timeout_minutes: u64,
    /// Opens its own window, so there is no output to wait for.
    pub own_window: bool,
}

/// Placeholders that the runner fills in.
pub const REPORT_PATH: &str = "{report}";
pub const VOLUME: &str = "{volume}";

/// Read-only checks that "Check everything" runs. DISM comes first because SFC
/// repairs from the store that DISM looks after.
pub const CHECKS: [Tool; 3] = [Tool::ImageCheck, Tool::FileCheck, Tool::PowerCheck];
pub const REPAIRS: [Tool; 2] = [Tool::ImageRepair, Tool::FileRepair];
pub const OTHERS: [Tool; 4] = [Tool::DiskCheck, Tool::BatteryReport, Tool::MemoryTest, Tool::DriverVerifier];

impl Tool {
    pub fn info(self) -> ToolInfo {
        let info = ToolInfo {
            name: "",
            purpose: "",
            changes: None,
            duration: "",
            needs_admin: true,
            program: "",
            arguments: &[],
            timeout_minutes: 60,
            own_window: false,
        };
        match self {
            Tool::ImageCheck => ToolInfo {
                name: "Windows image check",
                purpose: "Looks for damage in the copy of Windows that repairs are made from (DISM ScanHealth).",
                duration: "2 to 10 min",
                program: "Dism.exe",
                arguments: &["/English", "/Online", "/Cleanup-Image", "/ScanHealth"],
                ..info
            },
            Tool::FileCheck => ToolInfo {
                name: "Windows file check",
                purpose: "Compares Windows' own files with the originals (SFC verifyonly).",
                duration: "5 to 15 min",
                program: "sfc.exe",
                arguments: &["/verifyonly"],
                ..info
            },
            Tool::PowerCheck => ToolInfo {
                name: "Power use check",
                purpose: "Watches for 15 seconds what keeps the PC from saving power.",
                duration: "1 min",
                program: "powercfg.exe",
                arguments: &["/energy", "/duration", "15", "/output", REPORT_PATH],
                timeout_minutes: 5,
                ..info
            },
            Tool::ImageRepair => ToolInfo {
                name: "Repair the Windows image",
                purpose: "Replaces damaged parts of the image that repairs are made from (DISM RestoreHealth).",
                changes: Some("Replaces damaged Windows components with fresh copies, which it downloads from Windows Update."),
                duration: "5 to 30 min",
                program: "Dism.exe",
                arguments: &["/English", "/Online", "/Cleanup-Image", "/RestoreHealth"],
                timeout_minutes: 90,
                ..info
            },
            Tool::FileRepair => ToolInfo {
                name: "Repair Windows files",
                purpose: "Puts back the original of every damaged Windows file (SFC scannow).",
                changes: Some("Overwrites damaged or altered Windows files with the originals."),
                duration: "5 to 20 min",
                program: "sfc.exe",
                arguments: &["/scannow"],
                ..info
            },
            Tool::DiskCheck => ToolInfo {
                name: "Disk check",
                purpose: "Checks a drive's file system while Windows runs (chkdsk /scan).",
                changes: Some(
                    "Fixes small file system faults on the spot and queues larger ones for the next restart. If a drive may be failing, back it up first.",
                ),
                duration: "1 to 20 min",
                program: "chkdsk.exe",
                arguments: &[VOLUME, "/scan"],
                ..info
            },
            Tool::BatteryReport => ToolInfo {
                name: "Battery report",
                purpose: "Windows' own report on battery wear and recent use. Opens in your browser.",
                duration: "a few seconds",
                needs_admin: false,
                program: "powercfg.exe",
                arguments: &["/batteryreport", "/output", REPORT_PATH],
                timeout_minutes: 2,
                ..info
            },
            Tool::MemoryTest => ToolInfo {
                name: "Memory test",
                purpose: "Tests the RAM for faults. The result appears on the Crashes page after the restart.",
                changes: Some("Opens Windows Memory Diagnostic, which restarts the PC when you confirm there. Save your work first."),
                duration: "10 to 40 min, with a restart",
                program: "mdsched.exe",
                own_window: true,
                ..info
            },
            Tool::DriverVerifier => ToolInfo {
                name: "Driver Verifier",
                purpose: "Puts drivers under stress to catch the one that causes blue screens. For experienced users.",
                changes: Some(
                    "Opens Windows' Driver Verifier. Once you switch it on there, the PC can crash at every start until you run \"verifier /reset\", possibly from Safe Mode. Make a restore point first.",
                ),
                duration: "until you switch it off",
                program: "verifier.exe",
                own_window: true,
                ..info
            },
        }
    }
}

/// Accepts `C:` to `Z:` and nothing else.
pub fn volume_argument(volume: &str) -> Option<String> {
    let mut chars = volume.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some(letter), Some(':'), None) if letter.is_ascii_alphabetic() => Some(format!("{}:", letter.to_ascii_uppercase())),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The tool ran and found nothing wrong, or repaired everything.
    Good,
    /// The tool found something.
    Found,
    /// The tool did not do its job.
    Failed,
    /// It ran, but its answer is in a form this app cannot read.
    Unclear,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub verdict: Verdict,
    pub summary: String,
}

impl Outcome {
    fn new(verdict: Verdict, summary: impl Into<String>) -> Self {
        Self { verdict, summary: summary.into() }
    }
}

/// `report` is the file the tool wrote, for those that write one.
pub fn interpret(tool: Tool, exit_code: u32, output: &str, report: Option<&str>) -> Outcome {
    let says = |text: &str| output.contains(text);
    match tool {
        Tool::ImageCheck | Tool::ImageRepair if exit_code == 0 => {
            if says("No component store corruption detected") {
                Outcome::new(Verdict::Good, "No damage found.")
            } else if says("component store is repairable") {
                Outcome::new(Verdict::Found, "Damage found that can be repaired. Run Repair the Windows image.")
            } else if says("component store cannot be repaired") {
                Outcome::new(
                    Verdict::Found,
                    "Damage found that this tool cannot repair. Windows' own Reset this PC or an in-place upgrade can.",
                )
            } else if says("restore operation completed successfully") {
                Outcome::new(Verdict::Good, "The image is in order now.")
            } else {
                unclear(output)
            }
        }
        // SFC has no exit codes for its result and no switch for English.
        Tool::FileCheck | Tool::FileRepair => {
            if says("did not find any integrity violations") {
                Outcome::new(Verdict::Good, "All Windows files are original.")
            } else if says("successfully repaired") {
                Outcome::new(Verdict::Good, "Damaged files were found and repaired.")
            } else if says("unable to fix some") {
                Outcome::new(Verdict::Found, "Some files could not be repaired. Repair the Windows image first, then run this again.")
            } else if says("found integrity violations") {
                Outcome::new(Verdict::Found, "Damaged Windows files found. Run both repairs below, the image first.")
            } else if says("system repair pending") {
                Outcome::new(Verdict::Failed, "An earlier repair is waiting for a restart. Restart and try again.")
            } else if exit_code == 0 {
                unclear(output)
            } else {
                failed(exit_code, output)
            }
        }
        // chkdsk documents its exit codes, and they are the same in every language.
        Tool::DiskCheck => match exit_code {
            0 => Outcome::new(Verdict::Good, "No faults found in the file system."),
            1 => Outcome::new(Verdict::Good, "Faults were found and fixed."),
            2 | 3 => Outcome::new(
                Verdict::Found,
                "The drive could not be fully checked, or faults remain. A restart lets Windows finish the repair.",
            ),
            _ => failed(exit_code, output),
        },
        Tool::PowerCheck if report.is_some() => {
            let summary = power_report::summarize(report.unwrap_or_default());
            let mut text = summary.headline();
            for (line, count) in &summary.lines {
                text.push_str("\n• ");
                text.push_str(line);
                if *count > 1 {
                    text.push_str(&format!(" ({count} times)"));
                }
            }
            Outcome::new(Verdict::Good, text)
        }
        Tool::BatteryReport if exit_code == 0 => Outcome::new(Verdict::Good, "Opened in your browser."),
        Tool::BatteryReport => Outcome::new(Verdict::Failed, "Windows could not make the report. PCs without a battery have none."),
        _ => failed(exit_code, output),
    }
}

fn unclear(output: &str) -> Outcome {
    let last = output.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("no text");
    Outcome::new(Verdict::Unclear, format!("Finished. Windows said: {last}"))
}

fn failed(exit_code: u32, output: &str) -> Outcome {
    let reason = lookup::error_reason(exit_code).map(str::to_owned).or_else(|| {
        let line = output.lines().map(str::trim).rfind(|l| !l.is_empty())?;
        Some(format!("Windows said: {line}"))
    });
    Outcome::new(Verdict::Failed, format!("It did not finish (error {}). {}", code(exit_code), reason.unwrap_or_default()).trim_end())
}

fn code(exit_code: u32) -> String {
    if exit_code > 0xffff { format!("0x{exit_code:08X}") } else { exit_code.to_string() }
}

/// Newest percentage in the output of SFC, DISM or chkdsk.
pub fn progress(output: &str) -> Option<u8> {
    let before = &output[..output.rfind('%')?];
    let start = before
        .rfind(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')
        .map_or(0, |at| at + before[at..].chars().next().map_or(1, char::len_utf8));
    let number = before[start..].split(['.', ',']).next()?;
    number.parse::<u8>().ok().filter(|p| *p <= 100)
}

/// SFC writes UTF-16 when its output is redirected; the others use the
/// console's code page, whose ASCII half is all that the rules above need.
pub fn decode(bytes: &[u8]) -> String {
    let zeros = bytes.iter().skip(1).step_by(2).filter(|b| **b == 0).count();
    if bytes.len() >= 4 && zeros * 2 > bytes.len() / 2 {
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Tool; 9] = [
        Tool::ImageCheck,
        Tool::FileCheck,
        Tool::PowerCheck,
        Tool::ImageRepair,
        Tool::FileRepair,
        Tool::DiskCheck,
        Tool::BatteryReport,
        Tool::MemoryTest,
        Tool::DriverVerifier,
    ];

    #[test]
    fn check_everything_changes_nothing_and_the_rest_says_what_it_changes() {
        assert!(CHECKS.iter().all(|t| t.info().changes.is_none()));
        assert!(REPAIRS.iter().all(|t| t.info().changes.is_some()));
        assert!(ALL.iter().filter(|t| t.info().own_window).all(|t| t.info().changes.is_some()));
        assert_eq!(CHECKS.len() + REPAIRS.len() + OTHERS.len(), ALL.len());
        // Switches that alter the PC must not hide behind a "read-only" label.
        for tool in ALL.iter().filter(|t| t.info().changes.is_none()) {
            assert!(!tool.info().arguments.iter().any(|a| ["/scannow", "/RestoreHealth", "/scan", "/f", "/r"].contains(a)));
        }
    }

    #[test]
    fn only_a_drive_letter_reaches_the_command_line() {
        assert_eq!(volume_argument("d:").as_deref(), Some("D:"));
        for bad in ["", "C", "C:\\", "C: /f", "C:&calc", "é:", "::"] {
            assert_eq!(volume_argument(bad), None, "{bad}");
        }
    }

    #[test]
    fn reads_the_tools_answers() {
        let sfc = |text| interpret(Tool::FileCheck, 0, text, None).verdict;
        assert_eq!(sfc("Windows Resource Protection did not find any integrity violations."), Verdict::Good);
        assert_eq!(sfc("Windows Resource Protection found integrity violations. For online"), Verdict::Found);
        assert_eq!(sfc("Der Windows-Ressourcenschutz hat keine Integritätsverletzungen gefunden."), Verdict::Unclear);
        let dism = interpret(Tool::ImageRepair, 0x800F_081F, "Error: 0x800f081f", None);
        assert_eq!(dism.verdict, Verdict::Failed);
        assert!(dism.summary.contains("0x800F081F") && dism.summary.contains("could not find the files"));
        assert_eq!(interpret(Tool::DiskCheck, 3, "", None).verdict, Verdict::Found);
        assert_eq!(interpret(Tool::PowerCheck, 0, "", Some("")).verdict, Verdict::Good);
        assert_eq!(interpret(Tool::PowerCheck, 5, "denied", None).verdict, Verdict::Failed);
    }

    #[test]
    fn progress_and_encodings() {
        assert_eq!(progress("Verification 7% complete.\rVerification 43% complete."), Some(43));
        assert_eq!(progress("[=====      62.3%      ]"), Some(62));
        assert_eq!(progress("Überprüfung 9 %"), None);
        assert_eq!(progress("no number"), None);
        let utf16: Vec<u8> = "Verification 5% complete.".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(&utf16), "Verification 5% complete.");
        assert_eq!(decode(b"plain"), "plain");
    }
}
