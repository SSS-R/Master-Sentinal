//! Turns raw Windows event-log records into a crash history.

use crate::model::{Boot, CrashEvent, CrashKind, MemoryTest, Unix};
use crate::stopcodes;

/// One event as the log stores it. `data` keeps names where the event has them;
/// older providers only have positions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawEvent {
    pub channel: String,
    pub provider: String,
    pub id: u32,
    pub level: u8,
    pub at: Unix,
    pub data: Vec<(String, String)>,
}

impl RawEvent {
    fn named(&self, name: &str) -> Option<&str> {
        self.data.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
    fn nth(&self, index: usize) -> &str {
        self.data.get(index).map_or("", |(_, v)| v.as_str())
    }
}

/// Reads the XML that `EvtRender` produces. Windows writes this XML itself, in
/// one fixed shape, so a full XML parser would add size and no safety.
pub fn parse_xml(xml: &str) -> Option<RawEvent> {
    let system = between(xml, "<System>", "</System>")?;
    let mut event = RawEvent {
        channel: unescape(between(system, "<Channel>", "</Channel>").unwrap_or("")),
        provider: unescape(attribute(between(system, "<Provider", ">")?, "Name")?),
        id: between(between(system, "<EventID", "</EventID>")?, ">", "").or(Some(""))?.trim().parse().ok()?,
        level: between(system, "<Level>", "</Level>").and_then(|l| l.parse().ok()).unwrap_or(0),
        at: chrono::DateTime::parse_from_rfc3339(attribute(between(system, "<TimeCreated", ">")?, "SystemTime")?).ok()?.timestamp(),
        data: Vec::new(),
    };
    let mut rest = &xml[xml.find("</System>")?..];
    while let Some(start) = rest.find("<Data") {
        rest = &rest[start + 5..];
        let Some(close) = rest.find('>') else { break };
        let (tag, body) = (&rest[..close], &rest[close + 1..]);
        let name = attribute(tag, "Name").unwrap_or("").to_owned();
        if tag.ends_with('/') {
            event.data.push((name, String::new()));
            rest = body;
        } else {
            let end = body.find("</Data>").unwrap_or(body.len());
            event.data.push((name, unescape(&body[..end])));
            rest = &body[end..];
        }
    }
    Some(event)
}

/// An empty `end` means "to the end of the text".
fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
    let from = text.find(start)? + start.len();
    let rest = &text[from..];
    if end.is_empty() { Some(rest) } else { rest.find(end).map(|to| &rest[..to]) }
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!("{name}="))? + name.len() + 1;
    let quote = tag[at..].chars().next()?;
    between(&tag[at..], &quote.to_string(), &quote.to_string())
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&").trim().to_owned()
}

/// Number of the physical drive in a path such as `\Device\Harddisk1\DR1`.
pub fn drive_index(device: &str) -> Option<u32> {
    let digits = device.split("Harddisk").nth(1)?;
    digits.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

fn hex(text: &str) -> Option<u32> {
    let token = text.trim().trim_start_matches("0x");
    let end = token.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(token.len());
    u32::from_str_radix(&token[..end], 16).ok()
}

/// `None` for events that are not trouble.
pub fn classify(event: &RawEvent) -> Option<CrashEvent> {
    let provider = event.provider.as_str();
    let mut stop_code = None;
    let (kind, subject, detail) = match (provider, event.id) {
        ("Microsoft-Windows-WER-SystemErrorReporting" | "BugCheck", 1001) => {
            stop_code = Some(hex(event.nth(0))?);
            (CrashKind::BlueScreen, String::new(), String::new())
        }
        ("Microsoft-Windows-Kernel-Power", 41) => {
            let code = event.named("BugcheckCode").and_then(|c| c.parse::<u32>().ok()).unwrap_or(0);
            let held = event.named("LongPowerButtonPressDetected") == Some("true")
                || event.named("PowerButtonTimestamp").is_some_and(|t| t != "0");
            if code != 0 {
                stop_code = Some(code);
                (CrashKind::BlueScreen, String::new(), String::new())
            } else if held {
                (
                    CrashKind::HeldPowerButton,
                    String::new(),
                    "The power button was held until the PC went off. People do this when it has frozen.".into(),
                )
            } else {
                (
                    CrashKind::PowerLoss,
                    String::new(),
                    "The PC stopped without shutting down and without a blue screen. Windows had no time to record why.".into(),
                )
            }
        }
        ("Microsoft-Windows-WHEA-Logger", id) => {
            let part = match id {
                16 | 17 => "PCI Express device",
                18 | 19 => "Processor",
                46..=49 => "Memory",
                _ => "Unnamed part",
            };
            // Event 29 is logged as a warning although its text says "fatal".
            let kind = if event.level <= 2 || id == 29 { CrashKind::HardwareError } else { CrashKind::CorrectedHardwareError };
            (kind, part.into(), "Reported by the hardware itself.".into())
        }
        ("Display", 4101) => {
            (CrashKind::GpuReset, driver_name(event.nth(0)), "The graphics driver stopped responding and Windows restarted it.".into())
        }
        ("nvlddmkm", 153) => {
            (CrashKind::GpuReset, "nvlddmkm".into(), "The NVIDIA driver reported that the graphics card stopped responding.".into())
        }
        // Live kernel dumps: the GPU hung without a blue screen.
        ("Windows Error Reporting", 1001) if event.nth(2) == "LiveKernelEvent" => match event.nth(5) {
            code @ ("141" | "117" | "1a8" | "1b8") => {
                (CrashKind::GpuReset, "Graphics card".into(), format!("The graphics card hung and was reset (LiveKernelEvent {code})."))
            }
            _ => return None,
        },
        ("disk", id @ (7 | 11 | 51 | 52 | 153 | 154)) => {
            let what = match id {
                7 => "The drive has a bad block.",
                11 => "The drive's controller reported an error.",
                51 => "Writing the page file to the drive failed.",
                52 => "The drive predicts that it will fail.",
                153 => "A read or write had to be repeated.",
                _ => "A read or write failed because of a hardware error.",
            };
            (CrashKind::DiskError, drive_subject(event), what.into())
        }
        ("storahci" | "stornvme", id @ (11 | 129)) => {
            let what = if id == 129 { "The drive stopped answering and was reset." } else { "The drive's controller reported an error." };
            (CrashKind::DiskError, "Storage controller".into(), what.into())
        }
        ("Ntfs" | "Microsoft-Windows-Ntfs", 55) => {
            let volume = event.named("DriveName").unwrap_or("A volume").to_owned();
            (CrashKind::FileSystemError, volume, "The file system structure is damaged.".into())
        }
        ("Application Error", 1000) => {
            let module = event.named("ModuleName").unwrap_or_else(|| event.nth(3));
            (
                CrashKind::AppCrash,
                app_name(event),
                if module.is_empty() || module == "unknown" { String::new() } else { format!("Failed in {module}.") },
            )
        }
        ("Application Hang", 1002) => (CrashKind::AppHang, app_name(event), "Stopped responding and was closed.".into()),
        _ => return None,
    };
    let (subject, detail) = match stop_code {
        Some(code) => (
            stopcodes::title(code),
            stopcodes::lookup(code).map_or("Not a code this app has an explanation for.", |c| c.meaning).to_owned(),
        ),
        None => (subject, detail),
    };
    Some(CrashEvent { at: event.at, kind, subject, detail, source: format!("{} / {} / {}", event.channel, provider, event.id), stop_code })
}

fn app_name(event: &RawEvent) -> String {
    event.named("AppName").unwrap_or_else(|| event.nth(0)).to_owned()
}

fn driver_name(text: &str) -> String {
    if text.is_empty() { "Graphics driver".into() } else { text.to_owned() }
}

fn drive_subject(event: &RawEvent) -> String {
    match event.data.iter().find_map(|(_, value)| drive_index(value)) {
        Some(index) => crate::rules::drive_subject(index),
        None => "A drive".into(),
    }
}

/// Classifies, sorts newest first, and joins the two records that Windows
/// writes for one blue screen (Kernel-Power 41 and the bug check report).
pub fn crash_history(events: &[RawEvent]) -> Vec<CrashEvent> {
    const SAME_CRASH_SECS: i64 = 300;
    let mut crashes: Vec<_> = events.iter().filter_map(classify).collect();
    crashes.sort_by_key(|c| std::cmp::Reverse(c.at));
    let mut kept: Vec<CrashEvent> = Vec::with_capacity(crashes.len());
    for crash in crashes {
        let repeated = crash.kind == CrashKind::BlueScreen
            && kept.iter().rev().take_while(|k| k.at - crash.at <= SAME_CRASH_SECS).any(|k| k.kind == CrashKind::BlueScreen);
        if !repeated {
            kept.push(crash);
        }
    }
    kept
}

/// Result of the Windows Memory Diagnostic, which only reports after a restart.
pub fn memory_test(event: &RawEvent) -> MemoryTest {
    // Ids from the provider's own manifest. The text is translated, they are not.
    let (passed, message) = match event.id {
        1101 | 1201 => (Some(true), "The test found no memory errors."),
        1102 | 1202 => (Some(false), "The test found memory errors."),
        1103 => (None, "The test was cancelled."),
        _ => (None, "The test could not finish."),
    };
    MemoryTest { at: event.at, passed, message: message.into() }
}

/// Boot timing: event 100 has the totals, 101 to 110 name what was slow.
pub fn boot_report(events: &[RawEvent]) -> Option<Boot> {
    let latest = events.iter().filter(|e| e.id == 100).max_by_key(|e| e.at)?;
    let number = |event: &RawEvent, name: &str| event.named(name).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let mut slow_parts: Vec<_> = events
        .iter()
        .filter(|e| (101..=110).contains(&e.id) && (e.at - latest.at).abs() < 600)
        .filter_map(|e| {
            let name = e.named("FriendlyName").filter(|n| !n.is_empty()).or_else(|| e.named("Name"))?;
            Some((name.to_owned(), number(e, "TotalTime")))
        })
        .collect();
    slow_parts.sort_by_key(|(_, ms)| std::cmp::Reverse(*ms));
    Some(Boot { at: latest.at, total_ms: number(latest, "BootTime"), main_path_ms: number(latest, "MainPathBootTime"), slow_parts })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(provider: &str, id: u32, at: Unix, data: &[(&str, &str)]) -> RawEvent {
        RawEvent {
            channel: "System".into(),
            provider: provider.into(),
            id,
            level: 2,
            at,
            data: data.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
        }
    }

    #[test]
    fn reads_event_xml() {
        let xml = "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System>\
            <Provider Name='Microsoft-Windows-WER-SystemErrorReporting' Guid='{x}' EventSourceName='BugCheck'/>\
            <EventID Qualifiers='16384'>1001</EventID><Version>0</Version><Level>2</Level>\
            <TimeCreated SystemTime='2026-12-30T10:00:00.1234567Z'/><Channel>System</Channel></System>\
            <EventData><Data Name='param1'>0x0000009f (0x3, 0x1)</Data><Data Name='empty'/>\
            <Data>C:\\Windows\\MEMORY.DMP &amp; co</Data></EventData></Event>";
        let event = parse_xml(xml).unwrap();
        assert_eq!((event.id, event.level, event.channel.as_str()), (1001, 2, "System"));
        assert_eq!(event.at, 1_798_624_800);
        assert_eq!(event.data[1], ("empty".into(), String::new()));
        assert_eq!(event.data[2].1, "C:\\Windows\\MEMORY.DMP & co");
        let crash = classify(&event).unwrap();
        assert_eq!(crash.kind, CrashKind::BlueScreen);
        assert_eq!(crash.subject, "0x9F DRIVER_POWER_STATE_FAILURE");
        assert!(parse_xml("<Event><System></System>").is_none());
    }

    #[test]
    fn power_loss_is_told_apart_from_a_blue_screen_and_a_held_button() {
        let kind = |data: &[(&str, &str)]| classify(&event("Microsoft-Windows-Kernel-Power", 41, 0, data)).unwrap().kind;
        assert_eq!(kind(&[("BugcheckCode", "0"), ("PowerButtonTimestamp", "0")]), CrashKind::PowerLoss);
        assert_eq!(kind(&[("BugcheckCode", "0"), ("PowerButtonTimestamp", "133500000")]), CrashKind::HeldPowerButton);
        assert_eq!(kind(&[("BugcheckCode", "292")]), CrashKind::BlueScreen);
    }

    #[test]
    fn one_blue_screen_is_counted_once() {
        let events = [
            event("Microsoft-Windows-Kernel-Power", 41, 1000, &[("BugcheckCode", "159")]),
            event("BugCheck", 1001, 1010, &[("", "0x0000009f (0x3)")]),
            event("BugCheck", 1001, 90_000, &[("", "0x00000124 (0x0)")]),
        ];
        let crashes = crash_history(&events);
        assert_eq!(crashes.iter().map(|c| c.at).collect::<Vec<_>>(), [90_000, 1010]);
    }

    #[test]
    fn names_the_drive_and_the_app() {
        let disk = classify(&event("disk", 153, 0, &[("", r"\Device\Harddisk2\DR2")])).unwrap();
        assert_eq!((disk.kind, disk.subject.as_str()), (CrashKind::DiskError, "Drive 2"));
        let app =
            classify(&event("Application Error", 1000, 0, &[("", "game.exe"), ("", "1.0"), ("", "x"), ("", "nvwgf2umx.dll")])).unwrap();
        assert_eq!((app.subject.as_str(), app.detail.as_str()), ("game.exe", "Failed in nvwgf2umx.dll."));
        assert!(classify(&event("Service Control Manager", 7000, 0, &[])).is_none());
    }

    #[test]
    fn boot_times() {
        let events = [
            event("p", 100, 1000, &[("BootTime", "95000"), ("MainPathBootTime", "30000")]),
            event("p", 101, 1001, &[("Name", "a.exe"), ("FriendlyName", "Slow App"), ("TotalTime", "9000")]),
            event("p", 103, 1001, &[("Name", "svc"), ("TotalTime", "12000")]),
            event("p", 101, 90_000, &[("Name", "old"), ("TotalTime", "1")]),
        ];
        let boot = boot_report(&events).unwrap();
        assert_eq!((boot.total_ms, boot.main_path_ms), (95_000, 30_000));
        assert_eq!(boot.slow_parts, [("svc".to_string(), 12_000), ("Slow App".to_string(), 9_000)]);
    }

    #[test]
    fn memory_test_results_do_not_depend_on_language() {
        assert_eq!(memory_test(&event("m", 1201, 5, &[])).passed, Some(true));
        assert_eq!(memory_test(&event("m", 1102, 5, &[])).passed, Some(false));
    }
}
