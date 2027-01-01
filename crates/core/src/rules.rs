//! Turns readings into findings.
//!
//! Three promises, and the tests hold the rules to them:
//! 1. A finding needs a value that was read and is bad. A value that could not
//!    be read never becomes a problem, and never becomes an all-clear.
//! 2. Every finding carries the evidence it rests on.
//! 3. Normal things (a full-speed CPU for a second, BitLocker switched off on
//!    a desktop, a third-party antivirus) are not dressed up as faults.

use crate::fmt;
use crate::lookup;
use crate::model::*;
use crate::probe::Probe;
use crate::settings::Settings;
use crate::stopcodes::{self, Suspect};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Worth knowing. Nothing is broken.
    Note,
    /// Something is wrong, or will be.
    Warning,
    /// Data, security or the PC's ability to run is at risk now.
    Critical,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Severity::Note => "Worth knowing",
            Severity::Warning => "Needs attention",
            Severity::Critical => "Act now",
        }
    }
}

/// The page that shows the evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Area {
    Live,
    Drives,
    Crashes,
    Security,
    Network,
    Startup,
    Hardware,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub severity: Severity,
    pub area: Area,
    pub title: String,
    pub detail: String,
    pub action: String,
    pub evidence: Vec<String>,
}

/// A failure counter that has gone up since an earlier reading.
#[derive(Clone, Debug, PartialEq)]
pub struct Growth {
    pub drive: String,
    pub counter: String,
    pub from: u64,
    pub to: u64,
    pub since: Unix,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Diagnosis {
    /// Worst first.
    pub findings: Vec<Finding>,
    pub checks_total: usize,
    /// (check, why it has no result)
    pub unread: Vec<(String, String)>,
}

impl Diagnosis {
    pub fn count(&self, severity: Severity) -> usize {
        self.findings.iter().filter(|f| f.severity == severity).count()
    }
    pub fn worst(&self) -> Option<Severity> {
        self.findings.first().map(|f| f.severity)
    }
    /// One sentence for the top of the page. It never says that the PC is
    /// healthy, only what the checks found.
    pub fn headline(&self) -> String {
        let (critical, warning) = (self.count(Severity::Critical), self.count(Severity::Warning));
        match (critical, warning) {
            (0, 0) => "No problems found".into(),
            (0, w) => format!("{} to look at", fmt::plural(w as i64, "problem")),
            (c, 0) => format!("{} to act on now", fmt::plural(c as i64, "problem")),
            (c, w) => format!("{} to act on now, {w} more to look at", fmt::plural(c as i64, "problem")),
        }
    }
    pub fn coverage(&self) -> String {
        let read = self.checks_total - self.unread.len();
        format!("{read} of {} checks have a result", self.checks_total)
    }
}

pub fn diagnose(snapshot: &Snapshot, settings: &Settings, growth: &[Growth], now: Unix) -> Diagnosis {
    let mut out = Vec::new();
    let deep = &snapshot.deep;
    let laptop = deep.hardware.ok().is_some_and(|h| h.is_laptop);

    live(&snapshot.live, settings, laptop, &mut out);
    let failing = drives(deep, settings, growth, &mut out);
    crashes(deep, &failing, now, &mut out);
    security(&deep.security, laptop, &mut out);
    updates(deep, now, &mut out);
    network(&deep.network, &mut out);
    startup(&deep.startup, &mut out);
    hardware(deep, laptop, &mut out);
    uptime(snapshot, &mut out);

    out.sort_by_key(|f| std::cmp::Reverse(f.severity));
    let checks = checks(deep);
    Diagnosis {
        findings: out,
        checks_total: checks.len(),
        unread: checks.into_iter().filter_map(|(name, reason)| Some((name.to_owned(), reason?))).collect(),
    }
}

fn checks(deep: &Deep) -> Vec<(&'static str, Option<String>)> {
    // Drives count as read only when their own health data came through.
    let smart = match &deep.drives {
        Probe::Ok(drives) => {
            let unread: Vec<_> = drives.iter().filter_map(|d| Some(format!("{}: {}", d.model, d.smart.reason()?))).collect();
            (!unread.is_empty()).then(|| unread.join("; "))
        }
        other => other.reason(),
    };
    let crash_gaps = match &deep.crashes {
        Probe::Ok(log) => (!log.gaps.is_empty()).then(|| log.gaps.join("; ")),
        other => other.reason(),
    };
    vec![
        ("Hardware", deep.hardware.reason()),
        ("Windows version", deep.windows.reason()),
        ("Drive health", smart),
        ("Crash history", crash_gaps),
        ("Devices", deep.devices.reason()),
        ("Displays", deep.displays.reason()),
        ("Battery", deep.battery.reason()),
        ("Antivirus", deep.security.antivirus.reason()),
        ("Defender", deep.security.defender.reason()),
        ("Firewall", deep.security.firewall.reason()),
        ("Drive encryption", deep.security.encryption.reason()),
        ("Secure Boot", deep.security.secure_boot.reason()),
        ("Windows Update services", deep.updates.services.reason()),
        ("Update history", deep.updates.history.reason()),
        ("Network", deep.network.reason()),
        ("Startup apps", deep.startup.items.reason()),
        ("Services", deep.startup.services.reason()),
        ("Boot time", deep.startup.boot.reason()),
    ]
}

struct Draft<'a> {
    out: &'a mut Vec<Finding>,
    area: Area,
}

impl Draft<'_> {
    fn add(
        &mut self,
        severity: Severity,
        title: impl Into<String>,
        detail: impl Into<String>,
        action: impl Into<String>,
        evidence: Vec<String>,
    ) {
        self.out.push(Finding { severity, area: self.area, title: title.into(), detail: detail.into(), action: action.into(), evidence });
    }
}

const GB: u64 = 1 << 30;

fn live(live: &Live, settings: &Settings, laptop: bool, out: &mut Vec<Finding>) {
    let mut f = Draft { out, area: Area::Live };

    if let Some(average) = live.cpu.minute_average.filter(|a| *a >= 90.0) {
        let busiest = live.top_cpu.first();
        f.add(
            Severity::Warning,
            "The processor has been busy for a full minute",
            busiest.map_or("Something is using almost all of it.".into(), |p| format!("{} uses the most.", p.name)),
            "If you did not start something heavy, close that program on the Live page's list or in Task Manager.",
            std::iter::once(format!("{average:.0}% average over the last minute"))
                .chain(live.top_cpu.iter().take(3).map(|p| format!("{}: {:.0}%", p.name, p.cpu)))
                .collect(),
        );
    }

    let memory = &live.memory;
    if memory.total > 0 {
        let (used, commit) = (memory.used_percent(), memory.commit_percent());
        if used >= 92.0 || commit >= 92.0 {
            f.add(
                Severity::Warning,
                "Memory is nearly full",
                "Windows has to move data to the drive to make room, which makes everything slow. Programs can crash when it runs out.",
                "Close what you do not need. If this happens in normal use, the PC would benefit from more RAM.",
                std::iter::once(format!("{used:.0}% of RAM in use, {commit:.0}% of the total Windows can promise"))
                    .chain(live.top_memory.iter().take(3).map(|p| format!("{}: {}", p.name, fmt::bytes(p.memory))))
                    .collect(),
            );
        }
    }

    // Laptop GPUs are built to run hotter.
    let warn = settings.gpu_warn_c as f32 + if laptop { 5.0 } else { 0.0 };
    for gpu in &live.gpus {
        let Some(temperature) = gpu.temperature_c.filter(|t| *t >= warn) else { continue };
        let severity = if temperature >= warn + 10.0 { Severity::Critical } else { Severity::Warning };
        f.add(
            severity,
            format!("{} is running hot", gpu.name),
            "It slows itself down when it gets too hot, and long periods of heat shorten its life.",
            "Check that its fans spin and that dust or a wall is not blocking the air.",
            vec![format!("{temperature:.0} °C now, warning set at {warn:.0} °C")],
        );
    }

    f.area = Area::Drives;
    for volume in live.volumes.iter().filter(|v| v.kind == VolumeKind::Fixed && v.total > 0) {
        let free = volume.free_percent();
        let name = &volume.mount;
        let evidence = vec![format!("{} free of {} ({free:.0}%)", fmt::bytes(volume.free), fmt::bytes(volume.total))];
        if volume.is_system && volume.free < 5 * GB && free < 20.0 {
            f.add(
                Severity::Critical,
                format!("{name} has almost no space left"),
                "Windows runs from this drive. Without free space, updates fail and programs crash.",
                "Free some space now: Settings, System, Storage shows what takes the most.",
                evidence,
            );
        } else if free < settings.disk_free_percent as f32 && volume.free < 50 * GB {
            f.add(
                Severity::Warning,
                format!("{name} is running out of space"),
                if volume.is_system { "Windows needs room here for updates and temporary files." } else { "New files will soon not fit." },
                "Settings, System, Storage shows what takes the most.",
                evidence,
            );
        }
    }
}

const BACK_UP: &str = "Back up what is on it now, then plan to replace it. Do not run repairs or long tests on it before the backup.";

/// Returns the numbers of the drives that show signs of failure.
fn drives(deep: &Deep, settings: &Settings, growth: &[Growth], out: &mut Vec<Finding>) -> Vec<u32> {
    let mut f = Draft { out, area: Area::Drives };
    let events = deep.crashes.ok().map_or(&[][..], |log| &log.events);
    let mut failing = Vec::new();
    for drive in deep.drives.ok().into_iter().flatten() {
        let name = drive_name(drive);
        let mut bad = Vec::new();
        // The drive or Windows says itself that it is failing.
        let mut urgent = false;
        let mut worn = Vec::new();
        let mut interface_errors = 0;

        match drive.smart.ok() {
            Some(Smart::Nvme(n)) => {
                const FLAGS: [(u8, &str); 4] = [
                    (0x01, "The drive says its spare blocks are nearly used up"),
                    (0x04, "The drive says it has become unreliable"),
                    (0x08, "The drive has switched itself to read-only"),
                    (0x10, "The drive's power-loss protection has failed"),
                ];
                bad.extend(FLAGS.iter().filter(|(bit, _)| n.critical_warning & bit != 0).map(|(_, text)| text.to_string()));
                urgent = !bad.is_empty();
                if n.media_errors > 0 {
                    bad.push(format!("{} media errors: data that could not be read back correctly", n.media_errors));
                }
                if n.percentage_used >= 90 {
                    worn.push(format!("{}% of its rated life used, {} written", n.percentage_used, fmt::bytes(n.data_written_bytes)));
                }
            }
            Some(Smart::Ata(ata)) => {
                for a in &ata.attributes {
                    if a.pre_fail && a.threshold > 0 && a.current <= a.threshold {
                        bad.push(format!("{} is at {}, at or below the maker's failure limit of {}", a.name, a.current, a.threshold));
                        urgent = true;
                    }
                }
                bad.extend(ata.damage(drive.is_ssd == Some(true)).map(|(id, count)| {
                    let what = match id {
                        5 => "bad spots already replaced with spares",
                        187 => "reads that failed even after error correction",
                        197 => "spots it cannot read right now",
                        _ => "bad spots found by its own scan",
                    };
                    format!("{count} {what}")
                }));
                interface_errors = ata.value(199).unwrap_or(0);
            }
            None => {}
        }
        if let Some(status) = drive.windows_status.as_deref().filter(|s| matches!(*s, "Warning" | "Unhealthy")) {
            bad.push(format!("Windows reports this drive as {status}"));
            urgent |= status == "Unhealthy";
        }
        let grown: Vec<_> = growth
            .iter()
            .filter(|g| g.drive == drive.serial)
            .map(|g| format!("{} rose from {} to {} since {}", g.counter, g.from, g.to, fmt::date(g.since)))
            .collect();
        let getting_worse = growth.iter().any(|g| g.drive == drive.serial && g.counter != "interface CRC errors");

        if !bad.is_empty() {
            failing.push(drive.index);
            let subject = drive_subject(drive.index);
            let errors = events.iter().filter(|e| e.kind == CrashKind::DiskError && e.subject == subject).count();
            let severity = if urgent || getting_worse || errors > 0 { Severity::Critical } else { Severity::Warning };
            bad.extend(grown);
            if errors > 0 {
                bad.push(format!("{} in Windows' own log when reading or writing", fmt::plural(errors as i64, "error")));
                let blue = events.iter().filter(|e| e.stop_code.and_then(stopcodes::lookup).is_some_and(|c| c.suspect == Suspect::Storage));
                match blue.count() {
                    0 => {}
                    count => bad.push(format!("{} of the kind that a bad drive causes", fmt::plural(count as i64, "blue screen"))),
                }
            }
            f.add(
                severity,
                format!("{name} is showing signs of failure"),
                if errors > 0 {
                    "The drive's own counters and Windows' records agree: it already fails to read or write some data."
                } else if getting_worse {
                    "The damage is growing, which usually means that the drive is on its way out."
                } else {
                    "Drives in this state often keep working for a while, and then lose data without warning."
                },
                BACK_UP,
                bad,
            );
        } else if interface_errors > 0 && growth.iter().any(|g| g.drive == drive.serial) {
            f.add(
                Severity::Warning,
                format!("{name} has a bad connection"),
                "Data is getting garbled between the drive and the board. The drive itself is probably fine.",
                "Shut down, then reseat or replace the drive's data cable.",
                grown,
            );
        }
        if !worn.is_empty() {
            f.add(
                Severity::Note,
                format!("{name} is near the end of its rated life"),
                "The rating is the maker's estimate. Many drives last well past it.",
                "Keep a current backup and plan a replacement.",
                worn,
            );
        }
        // Spinning drives wear out from heat that an SSD shrugs off.
        let warn = if drive.is_ssd == Some(false) { settings.drive_warn_c.min(55) } else { settings.drive_warn_c };
        if let Some(temperature) = drive.temperature_c.filter(|t| *t >= warn as f32) {
            f.add(
                Severity::Warning,
                format!("{name} is running hot"),
                "It will slow down to protect itself.",
                "Improve the airflow around it. M.2 drives benefit from a heatsink.",
                vec![format!("{temperature:.0} °C now, warning set at {warn} °C")],
            );
        }
    }
    failing
}

pub fn drive_name(drive: &Drive) -> String {
    let model = if drive.model.is_empty() { format!("Drive {}", drive.index) } else { drive.model.clone() };
    if drive.mounts.is_empty() { model } else { format!("{model} ({})", drive.mounts.join(", ")) }
}

fn crashes(deep: &Deep, failing: &[u32], now: Unix, out: &mut Vec<Finding>) {
    let mut f = Draft { out, area: Area::Crashes };
    if let Some(Some(test)) = deep.memory_test.ok()
        && test.passed == Some(false)
    {
        f.add(
            Severity::Critical,
            "The memory test found errors",
            "Faulty RAM damages files and causes random crashes.",
            "Turn off XMP or EXPO in the BIOS and test again. If errors remain, test one module at a time to find the bad one.",
            vec![format!("Windows Memory Diagnostic, {}", fmt::date_time(test.at))],
        );
    }
    let Some(log) = deep.crashes.ok() else { return };
    let of = |kinds: &[CrashKind]| log.events.iter().filter(|e| kinds.contains(&e.kind)).collect::<Vec<_>>();
    let list = |events: &[&CrashEvent]| {
        let mut lines: Vec<_> = events
            .iter()
            .take(4)
            .map(|e| {
                let what = if e.subject.is_empty() { e.kind.label().to_owned() } else { name_drive(deep, &e.subject) };
                format!("{}: {what}", fmt::date_time(e.at))
            })
            .collect();
        if events.len() > 4 {
            lines.push(format!("and {} more", events.len() - 4));
        }
        lines
    };
    let recent = |events: &[&CrashEvent]| events.iter().filter(|e| now - e.at < 7 * 86_400).count();

    let blue = of(&[CrashKind::BlueScreen]);
    if let Some(newest) = blue.first() {
        let code = newest.stop_code.and_then(stopcodes::lookup);
        f.add(
            if recent(&blue) >= 2 { Severity::Critical } else { Severity::Warning },
            format!("{} in the last {} days", fmt::plural(blue.len() as i64, "blue screen"), log.days),
            format!("The latest: {}", newest.detail),
            code.map_or(Suspect::Driver, |c| c.suspect).next_step(),
            list(&blue),
        );
    }

    let lost = of(&[CrashKind::PowerLoss, CrashKind::HeldPowerButton]);
    if !lost.is_empty() {
        f.add(
            if recent(&lost) >= 2 { Severity::Critical } else { Severity::Warning },
            format!("The PC went off without shutting down {}", times(lost.len())),
            "Windows recorded no blue screen, so this was a power cut, a freeze that ended with the power button, or a hardware fault such as heat or a weak power supply.",
            "If the power did not fail at these times: check temperatures, undo overclocks, and check the power cables and power supply.",
            list(&lost),
        );
    }

    let hardware = of(&[CrashKind::HardwareError, CrashKind::CorrectedHardwareError]);
    if !hardware.is_empty() {
        let fatal = hardware.iter().any(|e| e.kind == CrashKind::HardwareError);
        f.add(
            if fatal { Severity::Critical } else { Severity::Warning },
            if fatal { "The hardware reported a fatal error" } else { "The hardware reported errors that it could correct" },
            "These reports come from the processor, memory or a slot, not from Windows.",
            Suspect::Hardware.next_step(),
            list(&hardware),
        );
    }

    let gpu = of(&[CrashKind::GpuReset]);
    if !gpu.is_empty() {
        f.add(
            Severity::Warning,
            format!("The graphics card stopped responding {}", times(gpu.len())),
            "The screen goes black for a moment, and games may close.",
            Suspect::Graphics.next_step(),
            list(&gpu),
        );
    }

    // The errors of a failing drive are already part of what is said about it.
    let told: Vec<_> = failing.iter().map(|index| drive_subject(*index)).collect();
    let mut disk = of(&[CrashKind::DiskError]);
    disk.retain(|e| !told.contains(&e.subject));
    if !disk.is_empty() {
        let mut subjects: Vec<String> = disk.iter().map(|e| name_drive(deep, &e.subject)).collect();
        subjects.sort();
        subjects.dedup();
        f.add(
            if recent(&disk) >= 5 { Severity::Critical } else { Severity::Warning },
            format!("Windows logged {} reading or writing {}", fmt::plural(disk.len() as i64, "error"), fmt::join(&subjects)),
            format!("The latest: {}", disk[0].detail),
            Suspect::Storage.next_step(),
            list(&disk),
        );
    }

    let damaged = of(&[CrashKind::FileSystemError]);
    if !damaged.is_empty() {
        f.add(
            Severity::Critical,
            "Windows found damage in a file system",
            "Files on this volume may be unreadable, and the damage can spread.",
            "Back up what you need from it, then run the disk check on the Repair page.",
            list(&damaged),
        );
    }

    let mut apps: Vec<(&str, usize)> = Vec::new();
    for event in of(&[CrashKind::AppCrash, CrashKind::AppHang]) {
        match apps.iter_mut().find(|(name, _)| *name == event.subject) {
            Some((_, count)) => *count += 1,
            None => apps.push((&event.subject, 1)),
        }
    }
    apps.retain(|(_, count)| *count >= 3);
    apps.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    if let Some((worst, _)) = apps.first() {
        f.add(
            Severity::Note,
            format!("{worst} keeps crashing"),
            "One program that crashes is usually that program's fault. Several different ones point at RAM or a driver.",
            "Update or reinstall it. If many programs are listed, run the memory test on the Repair page.",
            apps.iter().take(5).map(|(name, count)| format!("{name}: {}", times(*count))).collect(),
        );
    }
}

fn times(count: usize) -> String {
    match count {
        1 => "once".into(),
        2 => "twice".into(),
        n => format!("{n} times"),
    }
}

/// What the event log parser calls a drive.
pub fn drive_subject(index: u32) -> String {
    format!("Drive {index}")
}

impl CrashEvent {
    /// `Drive error: WD_BLACK SN770 1TB (C:)`
    pub fn title(&self, deep: &Deep) -> String {
        let label = self.kind.label();
        if self.subject.is_empty() { label.into() } else { format!("{label}: {}", name_drive(deep, &self.subject)) }
    }
}

/// `Drive 2` from the event log becomes the drive's model where it is known.
fn name_drive(deep: &Deep, subject: &str) -> String {
    let index = subject.strip_prefix("Drive ").and_then(|n| n.parse::<u32>().ok());
    let known = deep.drives.ok().into_iter().flatten().find(|d| Some(d.index) == index);
    known.map_or_else(|| subject.to_owned(), drive_name)
}

fn security(security: &Security, laptop: bool, out: &mut Vec<Finding>) {
    let mut f = Draft { out, area: Area::Security };
    let other_antivirus = security.antivirus.ok().into_iter().flatten().any(|p| p.active && !p.name.contains("Defender"));

    if let Some(products) = security.antivirus.ok() {
        if !products.iter().any(|p| p.active) {
            f.add(
                Severity::Critical,
                "No antivirus is protecting this PC",
                "Windows Security lists no active antivirus.",
                "Open Windows Security, Virus & threat protection, and turn real-time protection on.",
                if products.is_empty() {
                    vec!["No antivirus is registered".into()]
                } else {
                    products.iter().map(|p| format!("{}: off", p.name)).collect()
                },
            );
        }
        for product in products.iter().filter(|p| p.active && !p.up_to_date) {
            f.add(
                Severity::Warning,
                format!("{} is out of date", product.name),
                "It cannot recognise the newest threats.",
                "Open it and check for updates.",
                vec!["Reported by Windows Security".into()],
            );
        }
    }
    if let Some(defender) = security.defender.ok().filter(|_| !other_antivirus) {
        let already_reported = security.antivirus.ok().is_some_and(|list| !list.iter().any(|p| p.active));
        if defender.real_time_on == Some(false) && !already_reported {
            f.add(
                Severity::Critical,
                "Defender's real-time protection is off",
                "Files are not checked when you open them.",
                "Open Windows Security, Virus & threat protection, and turn it on.",
                vec!["Real-time protection: off".into()],
            );
        }
        if let Some(age) = defender.signature_age_days.filter(|age| (7..60_000).contains(age)) {
            f.add(
                Severity::Warning,
                "Defender's threat list is old",
                "It normally updates every day.",
                "Open Windows Security, Virus & threat protection, and check for updates.",
                vec![format!("Last updated {age} days ago")],
            );
        }
    }
    if let Some(profiles) = security.firewall.ok() {
        let off: Vec<_> = profiles.iter().filter(|p| !p.on).collect();
        if !off.is_empty() {
            f.add(
                if off.iter().any(|p| p.in_use) { Severity::Warning } else { Severity::Note },
                "Windows Firewall is off",
                "Other devices on the network can reach services on this PC. If another firewall is installed, this is expected.",
                "Open Windows Security, Firewall & network protection, and turn it on.",
                off.iter().map(|p| format!("{} network: off{}", p.name, if p.in_use { ", in use now" } else { "" })).collect(),
            );
        }
    }
    if laptop {
        let open: Vec<_> = security
            .encryption
            .ok()
            .into_iter()
            .flatten()
            .filter(|v| v.state == Encryption::Off)
            .map(|v| format!("{}: not encrypted", v.mount))
            .collect();
        if !open.is_empty() {
            f.add(
                Severity::Note,
                "This laptop's drive is not encrypted",
                "Anyone who takes the laptop can read the files on it.",
                "Turn on Device encryption or BitLocker in Settings, Privacy & security, and save the recovery key somewhere else first.",
                open,
            );
        }
    }
    if let Some(boot) = security.secure_boot.ok() {
        if !boot.on {
            f.add(
                Severity::Note,
                "Secure Boot is off",
                "It stops malware from starting before Windows. Some games' anti-cheat needs it too.",
                "Turn it on in the BIOS. If the drive uses the old MBR layout, convert it first or Windows will not start.",
                vec!["Secure Boot: off".into()],
            );
        } else if matches!(boot.certificates_2023, CertUpdate::NotStarted | CertUpdate::InProgress) || boot.update_error.is_some() {
            let mut evidence = vec![format!("2023 certificates: {}", boot.certificates_2023.label())];
            evidence.extend(boot.update_error.map(|e| format!("Last attempt failed with 0x{e:X}")));
            f.add(
                Severity::Note,
                "Secure Boot still uses certificates that expired in 2026",
                "The PC keeps starting normally, but it cannot get new protection for the start-up process. This is also what TPM-WMI errors in Event Viewer are about.",
                "Install all Windows updates and restart twice. If it stays like this, look for a BIOS update from the board's maker.",
                evidence,
            );
        }
    }
}

fn updates(deep: &Deep, now: Unix, out: &mut Vec<Finding>) {
    let mut f = Draft { out, area: Area::Security };
    if let Some(windows) = deep.windows.ok() {
        let today = lookup::day(now);
        if let Some(end) = lookup::support_ends(windows).filter(|end| *end < today) {
            let ten = windows.build < 22000;
            f.add(
                if ten { Severity::Note } else { Severity::Warning },
                format!("{} {} no longer gets normal security updates", windows.name, windows.release),
                if ten { "PCs that joined Extended Security Updates are still covered until October 2027. This app cannot tell whether this one has." } else { "New security holes stay open on this version." },
                if ten { "Open Settings, Update & Security, Windows Update. If it offers to enrol, this PC is not covered yet." } else { "Open Settings, Windows Update, and install the newer version of Windows 11." },
                vec![format!("Support ended {}", end.format("%d %B %Y")), format!("Build {}.{}", windows.build, windows.revision)],
            );
        }
    }
    let disabled: Vec<_> =
        deep.updates.services.ok().into_iter().flatten().filter(|s| s.disabled).map(|s| format!("{}: disabled", s.name)).collect();
    if !disabled.is_empty() {
        f.add(
            Severity::Warning,
            "Windows Update is switched off",
            "Security fixes will not install. Some \"tweak\" tools do this.",
            "Undo the change in the tool that made it, or set these services back to Manual in Services.",
            disabled,
        );
    }
    if let Some(history) = deep.updates.history.ok() {
        let newest = history.iter().filter(|u| u.succeeded).map(|u| u.at).max();
        if let Some(at) = newest.filter(|at| now - at > 60 * 86_400) {
            f.add(
                Severity::Warning,
                "No update has installed for two months",
                "Windows normally installs a security update every month.",
                "Open Settings, Windows Update, and check for updates.",
                vec![format!("Last successful update: {}", fmt::date(at))],
            );
        }
        // A failure only matters while the same update has not succeeded since.
        let mut failing: Vec<&InstalledUpdate> = Vec::new();
        for update in history.iter().filter(|u| !u.succeeded && now - u.at < 30 * 86_400) {
            let fixed = history.iter().any(|u| u.succeeded && u.title == update.title && u.at >= update.at);
            if !fixed && !failing.iter().any(|known| known.title == update.title) {
                failing.push(update);
            }
        }
        if let Some(first) = failing.first() {
            f.add(
                Severity::Warning,
                format!("{} failed to install", fmt::plural(failing.len() as i64, "update")),
                first.error.and_then(lookup::error_reason).unwrap_or("Windows gave no reason that this app can explain."),
                "Restart and try again. If it fails again, run the Windows repair on the Repair page.",
                failing
                    .iter()
                    .take(4)
                    .map(|u| match u.error {
                        Some(code) => format!("{} (0x{code:08X})", u.title),
                        None => u.title.clone(),
                    })
                    .collect(),
            );
        }
    }
    if deep.updates.restart_pending.ok() == Some(&true) {
        f.add(
            Severity::Note,
            "A restart will finish an update",
            "An update is installed but not active yet.",
            "Restart when it suits you.",
            vec!["Windows has a restart pending".into()],
        );
    }
}

fn network(network: &Probe<Network>, out: &mut Vec<Finding>) {
    let mut f = Draft { out, area: Area::Network };
    let Some(net) = network.ok() else { return };
    // One finding for the first thing that is broken; the rest follow from it.
    if !net.adapters.iter().any(|a| a.up) {
        f.add(
            Severity::Warning,
            "This PC is not connected to a network",
            "No network adapter has a connection.",
            "Check the cable, or that Wi-Fi is on and airplane mode is off.",
            net.adapters.iter().map(|a| format!("{}: not connected", a.name)).collect(),
        );
    } else if net.gateways.is_empty() {
        f.add(
            Severity::Warning,
            "The network gives this PC no way out",
            "The adapter is connected, but the router did not hand out an address to send traffic through.",
            "Restart the router, then disconnect and reconnect.",
            vec!["No default gateway".into()],
        );
    } else if net.internet_works == Some(false) {
        f.add(
            Severity::Warning,
            "The internet cannot be reached",
            match net.gateway_ms {
                Some(_) => "The router answers, so the fault is between the router and your provider.",
                None => "The router does not answer pings either, though some routers never do.",
            },
            "Restart the router. If other devices are offline too, call the provider.",
            vec![
                format!("Router {}: {}", net.gateways[0], net.gateway_ms.map_or("no answer".into(), |ms| format!("{ms} ms"))),
                "1.1.1.1: no answer".into(),
            ],
        );
    } else if net.dns_works == Some(false) {
        f.add(
            Severity::Warning,
            "Website names cannot be looked up",
            "The internet works, but the DNS server does not answer, so pages do not load.",
            "Set the adapter's DNS to automatic, or to a public server such as 1.1.1.1.",
            net.dns_servers.iter().map(|s| format!("DNS server {s}")).collect(),
        );
    }
}

fn startup(startup: &Startup, out: &mut Vec<Finding>) {
    let mut f = Draft { out, area: Area::Startup };
    if let Some(boot) = startup.boot.ok().filter(|b| b.total_ms >= 120_000) {
        f.add(
            Severity::Note,
            "Windows takes long to start",
            boot.slow_parts
                .first()
                .map_or("Windows did not name a cause.".into(), |(name, _)| format!("Windows measured {name} as the slowest part.")),
            "Turn off startup apps that you do not need.",
            std::iter::once(format!("{} s on {}", boot.total_ms / 1000, fmt::date_time(boot.at)))
                .chain(boot.slow_parts.iter().take(3).map(|(name, ms)| format!("{name}: {:.1} s", *ms as f64 / 1000.0)))
                .collect(),
        );
    }
    let missing: Vec<_> = startup
        .items
        .ok()
        .into_iter()
        .flatten()
        .filter(|i| i.enabled && i.file_missing)
        .map(|i| format!("{}: {}", i.name, i.path.as_deref().unwrap_or(&i.command)))
        .collect();
    if !missing.is_empty() {
        f.add(
            Severity::Note,
            format!(
                "{} to a program that is gone",
                if missing.len() == 1 { "A startup entry points".into() } else { format!("{} startup entries point", missing.len()) }
            ),
            "Leftovers from something that was uninstalled. They do no harm, but they can cause an error message at sign-in.",
            "Turn them off in Task Manager, Startup apps.",
            missing,
        );
    }
    let failed: Vec<_> =
        startup.services.ok().into_iter().flatten().map(|s| format!("{}: error {}", s.display_name, s.exit_code)).collect();
    if !failed.is_empty() {
        f.add(
            Severity::Note,
            format!("{} failed to start", fmt::plural(failed.len() as i64, "service")),
            "They are set to run all the time and stopped with an error. It matters only if a program or feature is not working.",
            "Update or reinstall the program that each one belongs to.",
            failed,
        );
    }
}

fn hardware(deep: &Deep, laptop: bool, out: &mut Vec<Finding>) {
    let mut f = Draft { out, area: Area::Hardware };
    let problems: Vec<_> = deep.devices.ok().into_iter().flatten().filter(|d| !matches!(d.code, 22 | 45)).collect();
    if !problems.is_empty() {
        f.add(
            Severity::Warning,
            format!("{} not working", if problems.len() == 1 { "A device is".into() } else { format!("{} devices are", problems.len()) }),
            lookup::device_problem(problems[0].code),
            "Install its driver from the PC or board maker's site, or unplug the device if you do not use it.",
            problems.iter().take(6).map(|d| format!("{} (code {})", d.name, d.code)).collect(),
        );
    }
    if let Some(hw) = deep.hardware.ok() {
        let slow: Vec<_> = hw
            .memory
            .iter()
            .filter_map(|m| Some((m, m.rated_mts?, m.running_mts?)))
            // Boards round: 4800 against 4792 is the same speed.
            .filter(|(_, rated, running)| *running + 100 < *rated)
            .collect();
        if let Some((_, rated, running)) = slow.first() {
            f.add(
                Severity::Note,
                "The memory runs below its rated speed",
                "The modules can go faster than the board is running them.",
                if laptop {
                    "Laptops often fix this speed, and then nothing can be done."
                } else {
                    "Turn on XMP or EXPO in the BIOS. If the PC then becomes unstable, turn it off again."
                },
                vec![format!("Rated {rated} MT/s, running at {running} MT/s")],
            );
        }
        if hw.memory.len() == 1 && hw.memory_slots >= 2 && !laptop {
            f.add(
                Severity::Note,
                "Only one memory module is installed",
                "With two matching modules the processor can use both channels, which helps games in particular.",
                "Add a second module of the same kind.",
                vec![format!("1 of {} slots used", hw.memory_slots)],
            );
        }
    }
    for display in deep.displays.ok().into_iter().flatten().filter(|d| d.max_refresh_hz > d.refresh_hz + 5 && d.refresh_hz > 0) {
        f.add(
            Severity::Note,
            format!("{} could run at {} Hz", display.name, display.max_refresh_hz),
            format!("It is set to {} Hz. A higher rate looks smoother.", display.refresh_hz),
            "Settings, System, Display, Advanced display.",
            vec![format!("{} x {} at {} Hz", display.width, display.height, display.refresh_hz)],
        );
    }
    if let Some(battery) = deep.battery.ok().and_then(|b| b.as_ref())
        && let Some(health) = battery.health_percent().filter(|h| *h < 80.0)
    {
        f.add(
            if health < 50.0 { Severity::Warning } else { Severity::Note },
            format!("The battery holds {health:.0}% of what it did when new"),
            "This is wear, and it is normal with age.",
            "If it no longer lasts long enough, the battery can be replaced.",
            vec![format!("{:.1} Wh now, {:.1} Wh when new", battery.full_mwh as f64 / 1000.0, battery.design_mwh as f64 / 1000.0)],
        );
    }
}

fn uptime(snapshot: &Snapshot, out: &mut Vec<Finding>) {
    let days = snapshot.live.uptime_secs / 86_400;
    if days < 14 {
        return;
    }
    let fast_startup = snapshot.deep.windows.ok().and_then(|w| w.fast_startup).unwrap_or(false);
    Draft { out, area: Area::Live }.add(
        Severity::Note,
        format!("Windows has not restarted for {days} days"),
        if fast_startup {
            "Fast startup is on, so Shut down does not reset Windows. Only Restart does."
        } else {
            "Small faults build up over time."
        },
        "If something feels off, choose Restart before trying anything else.",
        vec![format!("Running for {}", fmt::duration(snapshot.live.uptime_secs))],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Unix = 1_798_700_000; // 31 December 2026

    fn run(snapshot: &Snapshot) -> Diagnosis {
        diagnose(snapshot, &Settings::default(), &[], NOW)
    }

    fn with_deep(deep: Deep) -> Snapshot {
        Snapshot { deep, ..Default::default() }
    }

    fn drive(smart: Probe<Smart>) -> Drive {
        Drive { model: "ACME SSD".into(), serial: "S1".into(), mounts: vec!["C:".into()], smart, ..Default::default() }
    }

    #[test]
    fn nothing_read_means_no_findings_and_no_all_clear() {
        let d = run(&Snapshot::default());
        assert!(d.findings.is_empty());
        assert_eq!(d.unread.len(), d.checks_total);
        assert_eq!(d.coverage(), format!("0 of {} checks have a result", d.checks_total));
    }

    #[test]
    fn unreadable_smart_is_listed_as_unread_and_is_not_a_finding() {
        let deep = Deep { drives: Probe::Ok(vec![drive(Probe::NeedsAdmin("SMART".into()))]), ..Default::default() };
        let d = run(&with_deep(deep));
        assert!(d.findings.is_empty());
        let (_, reason) = d.unread.iter().find(|(name, _)| name == "Drive health").unwrap();
        assert!(reason.contains("ACME SSD") && reason.contains("administrator"));
    }

    #[test]
    fn a_failing_nvme_drive_is_critical_and_a_worn_one_is_a_note() {
        let find = |health: NvmeHealth| {
            let deep = Deep { drives: Probe::Ok(vec![drive(Probe::Ok(Smart::Nvme(health)))]), ..Default::default() };
            run(&with_deep(deep)).findings
        };
        let failing = find(NvmeHealth { critical_warning: 0x04, ..Default::default() });
        assert_eq!(failing[0].severity, Severity::Critical);
        assert_eq!(failing[0].title, "ACME SSD (C:) is showing signs of failure");
        let worn = find(NvmeHealth { percentage_used: 96, ..Default::default() });
        assert_eq!((worn.len(), worn[0].severity), (1, Severity::Note));
        assert!(find(NvmeHealth { percentage_used: 40, unsafe_shutdowns: 300, ..Default::default() }).is_empty());
    }

    #[test]
    fn growing_damage_raises_the_severity_and_old_cable_errors_stay_quiet() {
        let ata = |id, raw| Smart::Ata(AtaHealth { attributes: vec![AtaAttribute { id, raw, current: 100, ..Default::default() }] });
        let snapshot = |smart| with_deep(Deep { drives: Probe::Ok(vec![drive(Probe::Ok(smart))]), ..Default::default() });
        let growth = |counter: &str| Growth { drive: "S1".into(), counter: counter.into(), from: 5, to: 9, since: 0 };

        let steady = run(&snapshot(ata(5, 9)));
        assert_eq!(steady.findings[0].severity, Severity::Warning);
        let rising = diagnose(&snapshot(ata(5, 9)), &Settings::default(), &[growth("reallocated sectors")], NOW);
        assert_eq!(rising.findings[0].severity, Severity::Critical);

        // Worn blocks are normal on an SSD.
        let mut ssd = drive(Probe::Ok(ata(5, 9)));
        ssd.is_ssd = Some(true);
        assert!(run(&with_deep(Deep { drives: Probe::Ok(vec![ssd]), ..Default::default() })).findings.is_empty());

        assert!(run(&snapshot(ata(199, 40))).findings.is_empty());
        let cable = diagnose(&snapshot(ata(199, 40)), &Settings::default(), &[growth("interface CRC errors")], NOW);
        assert!(cable.findings[0].title.contains("bad connection"));
    }

    #[test]
    fn a_third_party_antivirus_silences_defender_rules() {
        let security = |active| Security {
            antivirus: Probe::Ok(vec![AntivirusProduct { name: "OtherAV".into(), active, up_to_date: true }]),
            defender: Probe::Ok(Defender { real_time_on: Some(false), signature_age_days: Some(400) }),
            ..Default::default()
        };
        assert!(run(&with_deep(Deep { security: security(true), ..Default::default() })).findings.is_empty());
        let off = run(&with_deep(Deep { security: security(false), ..Default::default() })).findings;
        assert_eq!(off.iter().filter(|f| f.severity == Severity::Critical).count(), 1);
    }

    #[test]
    fn encryption_matters_on_laptops_only() {
        let deep = |is_laptop| Deep {
            hardware: Probe::Ok(Hardware { is_laptop, ..Default::default() }),
            security: Security {
                encryption: Probe::Ok(vec![EncryptedVolume { mount: "C:".into(), state: Encryption::Off }]),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(run(&with_deep(deep(false))).findings.is_empty());
        assert_eq!(run(&with_deep(deep(true))).findings[0].severity, Severity::Note);
    }

    #[test]
    fn a_big_drive_with_plenty_left_is_not_full() {
        let volume = |total: u64, free: u64, is_system| Snapshot {
            live: Live { volumes: vec![Volume { mount: "C:".into(), total, free, is_system, ..Default::default() }], ..Default::default() },
            ..Default::default()
        };
        assert!(run(&volume(8000 * GB, 400 * GB, false)).findings.is_empty());
        assert_eq!(run(&volume(500 * GB, 30 * GB, true)).findings[0].severity, Severity::Warning);
        assert_eq!(run(&volume(500 * GB, 2 * GB, true)).findings[0].severity, Severity::Critical);
    }

    #[test]
    fn crash_findings_name_the_drive_and_the_next_step() {
        let event = |kind, at, subject: &str, stop_code| CrashEvent {
            at,
            kind,
            subject: subject.into(),
            detail: "why".into(),
            source: String::new(),
            stop_code,
        };
        let deep = Deep {
            drives: Probe::Ok(vec![Drive { index: 2, ..drive(Probe::Ok(Smart::Nvme(NvmeHealth::default()))) }]),
            crashes: Probe::Ok(CrashLog {
                days: 30,
                events: vec![
                    event(CrashKind::BlueScreen, NOW - 100, "0x124", Some(0x124)),
                    event(CrashKind::BlueScreen, NOW - 200, "0x124", Some(0x124)),
                    event(CrashKind::DiskError, NOW - 300, "Drive 2", None),
                ],
                gaps: vec![],
            }),
            ..Default::default()
        };
        let d = run(&with_deep(deep));
        assert_eq!(d.findings[0].title, "2 blue screens in the last 30 days");
        assert_eq!(d.findings[0].severity, Severity::Critical);
        assert_eq!(d.findings[0].action, Suspect::Hardware.next_step());
        assert!(d.findings[1].title.contains("ACME SSD (C:)"));
        assert_eq!(d.headline(), "1 problem to act on now, 1 more to look at");
    }

    #[test]
    fn counters_and_event_log_become_one_critical_finding() {
        let now = 1_798_700_000;
        let mut pc = crate::demo::snapshot(now);
        let d = diagnose(&pc, &Settings::default(), &[], now);
        assert_eq!(d.findings[0].severity, Severity::Critical);
        assert!(d.findings[0].evidence.iter().any(|e| e.starts_with("4 errors in Windows' own log")), "{:?}", d.findings[0]);
        assert!(!d.findings.iter().any(|f| f.title.starts_with("Windows logged")));

        // The same errors with a drive that reports nothing bad stay on their own.
        if let Probe::Ok(drives) = &mut pc.deep.drives {
            drives[0].smart = Probe::Unsupported("test".into());
        }
        let d = diagnose(&pc, &Settings::default(), &[], now);
        assert!(d.findings.iter().any(|f| f.title.starts_with("Windows logged 4 errors")));
        assert!(!d.findings.iter().any(|f| f.area == Area::Drives));
    }

    #[test]
    fn a_failed_update_that_later_worked_is_not_reported() {
        let update = |days_ago: i64, succeeded| InstalledUpdate {
            at: NOW - days_ago * 86_400,
            title: "KB1".into(),
            succeeded,
            error: Some(0x8007_0643),
        };
        let deep = |history| Deep { updates: Updates { history: Probe::Ok(history), ..Default::default() }, ..Default::default() };
        assert!(run(&with_deep(deep(vec![update(3, false), update(1, true)]))).findings.is_empty());
        let still = run(&with_deep(deep(vec![update(5, true), update(1, false)])));
        assert!(still.findings[0].evidence[0].contains("0x80070643"));
    }

    #[test]
    fn network_reports_the_first_broken_link_only() {
        let net = Network { adapters: vec![Adapter::default()], internet_works: Some(false), dns_works: Some(false), ..Default::default() };
        let d = run(&with_deep(Deep { network: Probe::Ok(net), ..Default::default() }));
        assert_eq!(d.findings.len(), 1);
        assert!(d.findings[0].title.contains("not connected"));
    }

    #[test]
    fn free_performance_notes() {
        let stick = MemoryStick { rated_mts: Some(6000), running_mts: Some(4800), ..Default::default() };
        let deep = Deep {
            hardware: Probe::Ok(Hardware { memory: vec![stick.clone(), stick], memory_slots: 4, ..Default::default() }),
            displays: Probe::Ok(vec![Display { name: "Display 1".into(), refresh_hz: 60, max_refresh_hz: 165, ..Default::default() }]),
            devices: Probe::Ok(vec![DeviceProblem { name: "Old webcam".into(), code: 22 }]),
            ..Default::default()
        };
        let d = run(&with_deep(deep));
        assert_eq!(d.findings.len(), 2);
        assert!(d.findings.iter().all(|f| f.severity == Severity::Note && !f.evidence.is_empty()));
        assert_eq!(d.headline(), "No problems found");
    }
}
