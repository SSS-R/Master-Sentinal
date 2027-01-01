//! Turns the state into what the screens show.

use crate::state::{RECENT, State};
use crate::{
    AppWindow, AttributeRow, Data, Day, DriveView, EventRow, Fact, FindingRow, Meter, NavItem, Page, Section, Tone, ToolGroup, ToolRow,
    ToolState, chart,
};
use sentinal_core::history::Minute;
use sentinal_core::model::*;
use sentinal_core::probe::Probe;
use sentinal_core::rules::{Area, Severity, drive_name};
use sentinal_core::settings::{Settings, Theme};
use sentinal_core::tools::{self, Tool, Verdict};
use sentinal_core::{brand, fmt, lookup, report, smart};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::rc::Rc;

const TOOLS: [&[Tool]; 3] = [&tools::CHECKS, &tools::REPAIRS, &tools::OTHERS];
const MOST_EVENTS: usize = 100;

pub fn tool(id: i32) -> Option<Tool> {
    TOOLS.concat().get(usize::try_from(id).ok()?).copied()
}

fn list<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

/// Changes the rows that differ and leaves the others alone, so that a page
/// that updates every two seconds keeps its scroll position and focus.
fn update<T: Clone + PartialEq + 'static>(current: ModelRc<T>, rows: Vec<T>, set: impl FnOnce(ModelRc<T>)) {
    if current.row_count() != rows.len() || rows.is_empty() {
        return set(list(rows));
    }
    for (index, row) in rows.into_iter().enumerate() {
        if current.row_data(index).as_ref() != Some(&row) {
            current.set_row_data(index, row);
        }
    }
}

fn tone(severity: Severity) -> Tone {
    match severity {
        Severity::Note => Tone::Muted,
        Severity::Warning => Tone::Warning,
        Severity::Critical => Tone::Critical,
    }
}

fn page(area: Area) -> (Page, &'static str) {
    match area {
        Area::Live => (Page::Live, "Open Live"),
        Area::Drives => (Page::Drives, "Open Drives"),
        Area::Crashes => (Page::Crashes, "Open Crashes"),
        Area::Security => (Page::Security, "Open Security"),
        Area::Network => (Page::Network, "Open Network"),
        Area::Startup => (Page::Startup, "Open Startup"),
        Area::Hardware => (Page::Hardware, "Open Hardware"),
    }
}

/// Parts that never change while the app runs.
pub fn prepare(window: &AppWindow, data_folder: &str) {
    let data = window.global::<Data>();
    data.set_product(brand::PRODUCT.into());
    data.set_version(brand::VERSION.into());
    data.set_data_folder(data_folder.into());
    window.global::<crate::Draw>().on_line(|points, width, height| {
        let points: Vec<f32> = points.iter().collect();
        chart::line(&points, width, height).into()
    });
}

const THEMES: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

pub fn show_settings(window: &AppWindow, settings: &Settings) {
    let data = window.global::<Data>();
    let theme = THEMES.iter().position(|t| *t == settings.theme).unwrap_or(0) as i32;
    data.set_theme(theme);
    window.set_theme(theme);
    data.set_keep_watching(settings.keep_watching);
    data.set_gpu_warn(settings.gpu_warn_c as i32);
    data.set_drive_warn(settings.drive_warn_c as i32);
    data.set_free_warn(settings.disk_free_percent as i32);
}

pub fn read_settings(window: &AppWindow) -> Settings {
    let data = window.global::<Data>();
    Settings {
        theme: usize::try_from(data.get_theme()).ok().and_then(|i| THEMES.get(i)).copied().unwrap_or_default(),
        keep_watching: data.get_keep_watching(),
        gpu_warn_c: data.get_gpu_warn() as u32,
        drive_warn_c: data.get_drive_warn() as u32,
        disk_free_percent: data.get_free_warn() as u32,
    }
}

/// The numbers that move.
pub fn show_live(window: &AppWindow, state: &State) {
    let data = window.global::<Data>();
    let live = &state.snapshot.live;
    update(data.get_meters(), meters(state), |m| data.set_meters(m));
    update(data.get_volumes(), volumes(state), |m| data.set_volumes(m));
    update(data.get_cores(), live.cpu.per_core.clone(), |m| data.set_cores(m));
    let process = |p: &ProcessUsage, value: String| Fact {
        label: p.name.as_str().into(),
        value: value.into(),
        note: if p.count > 1 { format!("{} running", p.count).into() } else { SharedString::new() },
        ..Default::default()
    };
    update(data.get_top_cpu(), live.top_cpu.iter().map(|p| process(p, format!("{:.1}%", p.cpu))).collect(), |m| data.set_top_cpu(m));
    update(data.get_top_memory(), live.top_memory.iter().map(|p| process(p, fmt::bytes(p.memory))).collect(), |m| data.set_top_memory(m));
    data.set_live_note(
        format!(
            "{} programs and services running, PC on for {}. The charts cover the last three minutes.",
            live.process_count,
            fmt::duration(live.uptime_secs)
        )
        .into(),
    );
    data.set_own_memory(fmt::bytes(live.own_memory).into());
}

fn meters(state: &State) -> Vec<Meter> {
    let live = &state.snapshot.live;
    // Charts fill from the right, so that their width always is three minutes.
    let missing = std::iter::repeat_n(-1.0, RECENT - state.recent.len());
    let points = |value: &dyn Fn(&Live) -> f32| list(missing.clone().chain(state.recent.iter().map(value)).collect());
    let mut rows = vec![
        Meter {
            label: "Processor".into(),
            value: format!("{:.0}%", live.cpu.total).into(),
            note: live.top_cpu.first().map(|p| format!("{} uses the most", p.name).into()).unwrap_or_default(),
            points: points(&|l| l.cpu.total),
            ..Default::default()
        },
        Meter {
            label: "Memory".into(),
            value: format!("{:.0}%", live.memory.used_percent()).into(),
            note: format!("{} of {}", fmt::bytes(live.memory.used()), fmt::bytes(live.memory.total)).into(),
            tone: if live.memory.used_percent() >= 92.0 { Tone::Warning } else { Tone::Plain },
            points: points(&|l| l.memory.used_percent()),
            ..Default::default()
        },
    ];
    for (index, gpu) in live.gpus.iter().enumerate() {
        let memory = gpu.memory_used.map(|used| match gpu.memory_total {
            Some(total) if total > 0 => format!("{} of {}", fmt::bytes(used), fmt::bytes(total)),
            _ => fmt::bytes(used),
        });
        let temperature = gpu.temperature_c.map(|c| format!("{c:.0} °C"));
        let warned = state.diagnosis.findings.iter().find(|f| f.area == Area::Live && f.title.starts_with(&gpu.name));
        rows.push(Meter {
            label: gpu.name.as_str().into(),
            value: gpu.load.map_or("not stated".into(), |load| format!("{load:.0}%")).into(),
            note: [temperature, memory].into_iter().flatten().collect::<Vec<_>>().join(", ").into(),
            tone: warned.map_or(Tone::Plain, |f| tone(f.severity)),
            points: points(&|l| l.gpus.get(index).and_then(|g| g.load).unwrap_or(-1.0)),
            ..Default::default()
        });
    }
    // There is no "100%" for a network, so the chart fills with its own peak.
    let peak = state.recent.iter().map(|l| l.net.down + l.net.up).fold(1.0, f64::max);
    rows.push(Meter {
        label: "Network".into(),
        value: fmt::rate(live.net.down + live.net.up).into(),
        note: format!("{} in, {} out", fmt::rate(live.net.down), fmt::rate(live.net.up)).into(),
        points: points(&|l| ((l.net.down + l.net.up) / peak * 100.0) as f32),
        ..Default::default()
    });
    rows
}

fn volumes(state: &State) -> Vec<Meter> {
    let warned = |mount: &str| state.diagnosis.findings.iter().find(|f| f.area == Area::Drives && f.title.starts_with(mount));
    let volume = |v: &Volume| Meter {
        label: if v.label.is_empty() { v.mount.clone() } else { format!("{} {}", v.mount, v.label) }.into(),
        value: format!("{} free", fmt::bytes(v.free)).into(),
        note: format!("{:.0}% of {} used, {}", v.used_percent(), fmt::bytes(v.total), v.file_system).into(),
        percent: v.used_percent(),
        tone: warned(&v.mount).map_or(Tone::Plain, |f| tone(f.severity)),
        ..Default::default()
    };
    state.snapshot.live.volumes.iter().map(volume).collect()
}

/// Everything that follows from the slower checks.
pub fn show_checks(window: &AppWindow, state: &State, now: Unix) {
    let data = window.global::<Data>();
    let (deep, diagnosis) = (&state.snapshot.deep, &state.diagnosis);
    window.set_navigation(list(navigation(state)));

    data.set_elevated(state.snapshot.elevated);
    data.set_admin_helps(!state.snapshot.elevated && diagnosis.unread.iter().any(|(_, why)| why.contains("administrator")));
    data.set_scanning(state.scanning);
    let first_scan = state.scanning && state.scanned_at.is_none();
    let when = state.scanned_at.map(|at| format!(", at {}", fmt::clock(at))).unwrap_or_default();
    data.set_headline(if first_scan { "Checking this PC…".into() } else { diagnosis.headline().into() });
    data.set_coverage(format!("{}{when}.", diagnosis.coverage()).into());
    let finding = |f: &sentinal_core::rules::Finding| {
        let (page, page_name) = page(f.area);
        FindingRow {
            tone: tone(f.severity),
            label: f.severity.label().into(),
            title: f.title.as_str().into(),
            detail: f.detail.as_str().into(),
            action: f.action.as_str().into(),
            evidence: f.evidence.join("\n").into(),
            page,
            page_name: page_name.into(),
        }
    };
    update(data.get_findings(), diagnosis.findings.iter().map(finding).collect(), |m| data.set_findings(m));
    update(data.get_unread(), diagnosis.unread.iter().map(|(check, why)| format!("{check}: {why}").into()).collect(), |m| {
        data.set_unread(m)
    });

    data.set_drives_note(deep.drives.reason().unwrap_or_default().into());
    data.set_drives(list(deep.drives.ok().into_iter().flatten().map(|d| drive(d, state)).collect()));
    crashes(&data, deep, now);
    data.set_security(list(security(deep)));
    data.set_network(list(network(&deep.network)));
    data.set_startup(list(startup(&deep.startup)));
    data.set_hardware(list(hardware(&state.snapshot)));
    show_history(window, state, now);
    show_tools(window, state);
}

fn navigation(state: &State) -> Vec<NavItem> {
    let worst = |area: Area| {
        let found: Vec<_> = state.diagnosis.findings.iter().filter(|f| f.area == area && f.severity >= Severity::Warning).collect();
        (found.len() as i32, found.first().map_or(Tone::Plain, |f| tone(f.severity)))
    };
    let item = |page, label: &str, area: Option<Area>, starts_group| {
        let (count, tone) = area.map_or((0, Tone::Plain), worst);
        NavItem { page, label: label.into(), count, tone, starts_group }
    };
    vec![
        item(Page::Overview, "Overview", None, false),
        item(Page::Live, "Live", Some(Area::Live), true),
        item(Page::Drives, "Drives", Some(Area::Drives), false),
        item(Page::Crashes, "Crashes", Some(Area::Crashes), false),
        item(Page::Security, "Security", Some(Area::Security), false),
        item(Page::Network, "Network", Some(Area::Network), false),
        item(Page::Startup, "Startup", Some(Area::Startup), false),
        item(Page::Hardware, "Hardware", Some(Area::Hardware), false),
        item(Page::History, "History", None, true),
        item(Page::Repair, "Repair", None, false),
        item(Page::Settings, "Settings", None, true),
    ]
}

fn drive(drive: &Drive, state: &State) -> DriveView {
    let name = drive_name(drive);
    let kind = match drive.is_ssd {
        Some(true) => Some("SSD"),
        Some(false) => Some("hard drive"),
        None => None,
    };
    let facts: Vec<String> = [
        Some(fmt::bytes(drive.size)),
        kind.map(str::to_owned),
        Some(drive.bus.clone()),
        drive.temperature_c.map(|c| format!("{c:.0} °C")),
        (!drive.firmware.is_empty()).then(|| format!("firmware {}", drive.firmware)),
    ]
    .into_iter()
    .flatten()
    .filter(|text| !text.is_empty())
    .collect();
    let (has_limits, attributes) = match drive.smart.ok() {
        Some(Smart::Ata(ata)) => (true, ata.attributes.iter().map(|a| ata_row(ata, a, drive.is_ssd == Some(true))).collect()),
        Some(Smart::Nvme(nvme)) => (false, nvme_rows(nvme)),
        None => (false, Vec::new()),
    };
    let warned = state.diagnosis.findings.iter().find(|f| f.area == Area::Drives && f.title.starts_with(&name));
    let (tone, verdict) = match (warned, drive.smart.reason()) {
        (Some(f), _) => (tone(f.severity), format!("This drive {}. {}", f.title.trim_start_matches(&name).trim(), f.action)),
        (None, Some(reason)) => (Tone::Muted, reason),
        (None, None) => (Tone::Plain, format!("No warning signs in the {} values this drive reports.", attributes.len())),
    };
    DriveView { name: name.into(), facts: facts.join(", ").into(), verdict: verdict.into(), tone, has_limits, attributes: list(attributes) }
}

fn ata_row(ata: &AtaHealth, a: &AtaAttribute, is_ssd: bool) -> AttributeRow {
    let past_limit = a.pre_fail && a.threshold > 0 && a.current <= a.threshold;
    let value = ata.value(a.id).unwrap_or(a.raw);
    let tone = match a.id {
        id if past_limit || ata.damage(is_ssd).any(|(damaged, _)| damaged == id) => Tone::Critical,
        199 if value > 0 => Tone::Warning,
        _ => Tone::Plain,
    };
    let value = match a.id {
        190 | 194 => format!("{value} °C"),
        9 => hours(value),
        _ => value.to_string(),
    };
    AttributeRow {
        id: a.id.to_string().into(),
        name: a.name.as_str().into(),
        value: value.into(),
        limit: if a.threshold > 0 { format!("{} / {}", a.current, a.threshold) } else { a.current.to_string() }.into(),
        meaning: smart::attribute(a.id).map_or("The maker does not say.", |i| i.meaning).into(),
        tone,
    }
}

fn hours(hours: u64) -> String {
    if hours < 48 { fmt::plural(hours as i64, "hour") } else { fmt::plural(hours as i64 / 24, "day") }
}

fn nvme_rows(n: &NvmeHealth) -> Vec<AttributeRow> {
    let row = |name: &str, value: String, meaning: &str, bad: bool| AttributeRow {
        name: name.into(),
        value: value.into(),
        meaning: meaning.into(),
        tone: if bad { Tone::Critical } else { Tone::Plain },
        ..Default::default()
    };
    vec![
        row("Rated life used", format!("{}%", n.percentage_used), "The maker's estimate. Many drives last past 100%.", false),
        row(
            "Spare blocks left",
            format!("{}%", n.available_spare),
            &format!("Replacements for worn-out blocks. The drive warns below {}%.", n.spare_threshold),
            n.critical_warning & 1 != 0,
        ),
        row("Media errors", n.media_errors.to_string(), "Data that could not be read back correctly.", n.media_errors > 0),
        row("Written", fmt::bytes(n.data_written_bytes), "Over the drive's life.", false),
        row("Read", fmt::bytes(n.data_read_bytes), "Over the drive's life.", false),
        row("Switched on for", hours(n.power_on_hours), "", false),
        row("Power cycles", n.power_cycles.to_string(), "Times the drive was switched on.", false),
        row("Unsafe shutdowns", n.unsafe_shutdowns.to_string(), "Times power was cut without a proper shutdown.", false),
        row(
            "Time spent too hot",
            fmt::duration(60 * (n.warning_temp_minutes as u64 + n.critical_temp_minutes as u64)),
            "Above the limits that the maker set.",
            false,
        ),
    ]
}

fn event_tone(kind: CrashKind) -> Tone {
    match kind {
        kind if kind.is_system() => Tone::Critical,
        CrashKind::HardwareError | CrashKind::FileSystemError => Tone::Critical,
        CrashKind::AppCrash | CrashKind::AppHang => Tone::Plain,
        _ => Tone::Warning,
    }
}

fn crashes(data: &Data, deep: &Deep, now: Unix) {
    let log = match &deep.crashes {
        Probe::Ok(log) => log,
        other => return data.set_crash_summary(other.reason().unwrap_or_default().into()),
    };
    let system = log.events.iter().filter(|e| e.kind.is_system()).count();
    let mut summary = match (system, log.events.len() - system) {
        (0, 0) => format!("Windows recorded no crashes and no hardware errors in the last {} days.", log.days),
        (0, other) => {
            format!("Windows logged {} in the last {} days. The whole PC never went down.", fmt::plural(other as i64, "problem"), log.days)
        }
        (system, other) => format!(
            "In the last {} days the whole PC went down {}, and Windows logged {}.",
            log.days,
            if system == 1 { "once".into() } else { format!("{system} times") },
            fmt::plural(other as i64, "other problem")
        ),
    };
    if let Some(Some(test)) = deep.memory_test.ok() {
        summary += &format!(" Memory test on {}: {}", fmt::date(test.at), test.message);
    }
    for gap in &log.gaps {
        summary += &format!(" Not read: {gap}.");
    }
    data.set_crash_summary(summary.into());

    let mut days: Vec<Day> =
        (0..log.days as i64).rev().map(|ago| Day { label: fmt::date(now - ago * 86_400).into(), ..Default::default() }).collect();
    for event in &log.events {
        let ago = (lookup::day(now) - lookup::day(event.at)).num_days();
        let Some(day) = usize::try_from(log.days as i64 - 1 - ago).ok().and_then(|index| days.get_mut(index)) else { continue };
        *if event.kind.is_system() { &mut day.system } else { &mut day.other } += 1;
    }
    data.set_days(list(days));

    // A failing drive logs the same error hundreds of times.
    let same = |a: &CrashEvent, b: &CrashEvent| {
        a.kind == b.kind && a.subject == b.subject && a.detail == b.detail && lookup::day(a.at) == lookup::day(b.at)
    };
    let rows = log.events.chunk_by(same).take(MOST_EVENTS).map(|group| {
        let event = &group[0];
        let times = if group.len() > 1 { format!(", {} times that day", group.len()) } else { String::new() };
        EventRow {
            when: fmt::date_time(event.at).into(),
            title: format!("{}{times}", event.title(deep)).into(),
            detail: event.detail.as_str().into(),
            source: format!("Event Viewer: {}", event.source).into(),
            tone: event_tone(event.kind),
        }
    });
    data.set_crashes(list(rows.collect()));
}

fn fact(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Fact {
    Fact { label: label.into(), value: value.into(), ..Default::default() }
}

fn toned(label: impl Into<SharedString>, value: impl Into<SharedString>, bad: bool) -> Fact {
    Fact { tone: if bad { Tone::Warning } else { Tone::Plain }, ..fact(label, value) }
}

/// A section, or the reason why there is nothing in it.
fn section<T>(title: &str, probe: &Probe<T>, facts: impl FnOnce(&T) -> Vec<Fact>) -> Section {
    Section { title: title.into(), note: probe.reason().unwrap_or_default().into(), facts: list(probe.ok().map(facts).unwrap_or_default()) }
}

/// The same, for a list that can be empty.
fn listing<T>(title: &str, probe: &Probe<Vec<T>>, empty: &str, row: impl Fn(&T) -> Fact) -> Section {
    let mut section = section(title, probe, |rows| rows.iter().map(row).collect());
    if probe.ok().is_some_and(Vec::is_empty) {
        section.note = empty.into();
    }
    section
}

fn capital(text: &str) -> String {
    let mut text = text.to_owned();
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}

fn on(state: bool) -> &'static str {
    if state { "On" } else { "Off" }
}

fn security(deep: &Deep) -> Vec<Section> {
    let s = &deep.security;
    let third_party = s.antivirus.ok().is_some_and(|list| list.iter().any(|p| p.active && !p.name.contains("Defender")));
    vec![
        listing("Antivirus", &s.antivirus, "Windows lists none.", |p| Fact {
            note: if p.active && !p.up_to_date { "Its threat list is out of date.".into() } else { SharedString::new() },
            ..toned(p.name.as_str(), on(p.active), p.active && !p.up_to_date)
        }),
        section("Defender", &s.defender, |d| {
            let stated = |value: Option<bool>| value.map_or("Not stated", on);
            let mut facts = vec![toned("Real-time protection", stated(d.real_time_on), d.real_time_on == Some(false) && !third_party)];
            if let Some(days) = d.signature_age_days {
                facts.push(fact(
                    "Threat list",
                    if days == 0 { "From today".into() } else { format!("{} old", fmt::plural(days as i64, "day")) },
                ));
            }
            facts
        }),
        listing("Firewall", &s.firewall, "Windows lists no profiles.", |p| {
            let label = format!("{} networks", p.name);
            Fact { note: if p.in_use { "In use now".into() } else { SharedString::new() }, ..toned(label, on(p.on), !p.on) }
        }),
        listing("BitLocker drive encryption", &s.encryption, "No drives to report.", |v| fact(v.mount.as_str(), capital(v.state.label()))),
        section("Secure Boot", &s.secure_boot, |b| {
            let mut facts = vec![fact("Secure Boot", on(b.on))];
            if b.on {
                facts.push(Fact {
                    note: "They replace the ones from 2011, which expired in 2026.".into(),
                    ..toned("Certificates from 2023", capital(b.certificates_2023.label()), b.certificates_2023 == CertUpdate::NotStarted)
                });
            }
            facts
        }),
        section("Windows version", &deep.windows, |w| {
            let ends = lookup::support_ends(w).map(|day| format!("Security updates until {}.", day.format("%d %b %Y")));
            vec![Fact {
                note: ends.unwrap_or_default().into(),
                ..fact(w.name.as_str(), format!("{}, build {}.{}", w.release, w.build, w.revision))
            }]
        }),
        listing("Windows Update services", &deep.updates.services, "Windows lists none.", |u| {
            let state = if u.disabled {
                "Disabled"
            } else if u.running {
                "Running"
            } else {
                "Starts when needed"
            };
            toned(u.name.as_str(), state, u.disabled)
        }),
        listing("Latest updates", &deep.updates.history, "Windows lists none.", |u| {
            let why = u
                .error
                .filter(|_| !u.succeeded)
                .map(|code| format!("Error 0x{code:08X}. {}", lookup::error_reason(code).unwrap_or_default()));
            Fact {
                note: why.unwrap_or_default().into(),
                tone: if u.succeeded { Tone::Plain } else { Tone::Warning },
                ..fact(fmt::date(u.at), u.title.as_str())
            }
        }),
    ]
}

fn network(probe: &Probe<Network>) -> Vec<Section> {
    let connection = section("Connection", probe, |n| {
        let answer = |value: Option<bool>| value.map_or("Not tested", |works| if works { "Works" } else { "Does not work" });
        let time = |ms: Option<u32>| ms.map(|ms| format!("Answered in {ms} ms").into()).unwrap_or_default();
        vec![
            Fact {
                note: if n.tested { time(n.internet_ms) } else { "What Windows says. Nothing was sent.".into() },
                ..toned("Internet", answer(n.internet_works), n.internet_works == Some(false))
            },
            toned("Name lookup", answer(n.dns_works), n.dns_works == Some(false)),
            Fact { note: time(n.gateway_ms), ..fact("Router", if n.gateways.is_empty() { "None".into() } else { n.gateways.join(", ") }) },
            fact("DNS servers", if n.dns_servers.is_empty() { "None".into() } else { n.dns_servers.join(", ") }),
        ]
    });
    let adapters = section("Adapters", probe, |n| {
        let adapter = |a: &Adapter| {
            let state = if a.up { format!("Connected, {}", fmt::link_speed(a.link_bps)) } else { "Not connected".into() };
            Fact { note: a.description.as_str().into(), ..fact(a.name.as_str(), state) }
        };
        n.adapters.iter().map(adapter).collect()
    });
    vec![connection, adapters]
}

fn startup(startup: &Startup) -> Vec<Section> {
    let item = |i: &StartupItem| {
        let state = if i.file_missing { "The program is gone" } else { on(i.enabled) };
        let publisher = if i.publisher.is_empty() { "Unknown publisher" } else { &i.publisher };
        Fact {
            note: format!("{publisher} ({})\n{}", i.location, i.command).into(),
            path: i.path.clone().filter(|_| !i.file_missing).unwrap_or_default().into(),
            ..toned(i.name.as_str(), state, i.file_missing && i.enabled)
        }
    };
    vec![
        listing("Apps that start with Windows", &startup.items, "None.", item),
        section("Last start of Windows", &startup.boot, |b| {
            let seconds = |ms: u64| format!("{:.0} s", ms as f64 / 1000.0);
            let mut facts = vec![
                Fact { note: "Until the PC had settled down.".into(), ..fact("In total", seconds(b.total_ms)) },
                fact("Until the desktop", seconds(b.main_path_ms)),
            ];
            facts
                .extend(b.slow_parts.iter().take(5).map(|(name, ms)| fact(name.as_str(), format!("{} (slower than usual)", seconds(*ms)))));
            facts
        }),
        listing("Services that should run and do not", &startup.services, "None.", |s| Fact {
            note: lookup::error_reason(s.exit_code).unwrap_or_default().into(),
            ..toned(s.display_name.as_str(), format!("Stopped with error {}", s.exit_code), true)
        }),
    ]
}

fn hardware(snapshot: &Snapshot) -> Vec<Section> {
    let deep = &snapshot.deep;
    let mut computer = section("Computer", &deep.hardware, |h| {
        let joined = |maker: &str, model: &str| format!("{maker} {model}").trim().to_owned();
        let mut facts = vec![Fact {
            note: format!("{}, {}", fmt::plural(h.cores as i64, "core"), fmt::plural(h.threads as i64, "thread")).into(),
            ..fact("Processor", h.cpu_name.as_str())
        }];
        if !h.system_model.is_empty() {
            facts.push(fact("Model", joined(&h.system_maker, &h.system_model)));
        }
        facts.push(fact("Main board", joined(&h.board_maker, &h.board_model)));
        facts.push(fact("BIOS", joined(&h.bios_version, &h.bios_date)));
        facts
    });
    let gpus = snapshot.live.gpus.iter().map(|g| Fact {
        note: if g.driver.is_empty() { SharedString::new() } else { format!("Driver {}", g.driver).into() },
        ..fact("Graphics", g.name.as_str())
    });
    computer.facts = list(computer.facts.iter().chain(gpus).collect());

    let mut sections = vec![
        computer,
        section("Memory", &deep.hardware, |h| {
            let mut facts: Vec<_> = h.memory.iter().map(|m| fact(m.slot.as_str(), report::describe_stick(m))).collect();
            if h.memory_slots > 0 {
                facts.push(fact("Slots", format!("{} of {} in use", h.memory.len(), h.memory_slots)));
            }
            facts
        }),
        listing("Displays", &deep.displays, "Windows lists none.", |d| {
            let faster = d.max_refresh_hz > d.refresh_hz;
            let note = if faster { format!("It can do {} Hz at this resolution.", d.max_refresh_hz) } else { String::new() };
            Fact { note: note.into(), ..fact(d.name.as_str(), format!("{} × {} at {} Hz", d.width, d.height, d.refresh_hz)) }
        }),
        listing("Devices with problems", &deep.devices, "Windows reports none.", |d| Fact {
            note: format!("Code {} in Device Manager", d.code).into(),
            ..toned(d.name.as_str(), lookup::device_problem(d.code), true)
        }),
    ];
    // Desktops have none, which needs no section of its own.
    if deep.battery.ok().is_none_or(Option::is_some) {
        sections.push(section("Battery", &deep.battery, |battery| {
            let Some(b) = battery else { return Vec::new() };
            let mut facts = Vec::new();
            if let Some(charge) = b.charge_percent {
                facts.push(Fact {
                    note: if b.on_mains { "Plugged in".into() } else { "On battery".into() },
                    ..fact("Charge", format!("{charge}%"))
                });
            }
            if let Some(health) = b.health_percent() {
                facts.push(fact("Holds, compared with new", format!("{health:.0}%")));
            }
            if let Some(cycles) = b.cycles {
                facts.push(fact("Charge cycles", cycles.to_string()));
            }
            facts
        }));
    }
    sections
}

const HISTORY_MINUTES: i64 = sentinal_core::history::KEEP_SECS / 60;

fn show_history(window: &AppWindow, state: &State, now: Unix) {
    let data = window.global::<Data>();
    let start = now / 60 - HISTORY_MINUTES + 1;
    let mut slots: Vec<Option<Minute>> = vec![None; HISTORY_MINUTES as usize];
    for minute in &state.minutes {
        if let Some(slot) = usize::try_from(minute.at / 60 - start).ok().and_then(|index| slots.get_mut(index)) {
            *slot = Some(minute.clone());
        }
    }
    let points = |value: fn(&Minute) -> f32| list(slots.iter().map(|slot| slot.as_ref().map_or(-1.0, value)).collect());
    data.set_history_cpu(points(|m| m.cpu));
    data.set_history_memory(points(|m| m.memory));
    let day_start = |ago: i64| SharedString::from(fmt::date_time(now - ago * 86_400));
    data.set_history_days(list(vec![day_start(3), day_start(2), day_start(1)]));
    let slots = Rc::new(slots);
    data.on_history_at(move |position| {
        let index = ((position * HISTORY_MINUTES as f32) as usize).min(slots.len() - 1);
        let at = fmt::date_time((start + index as i64) * 60);
        match &slots[index] {
            None => format!("{at}: not recorded").into(),
            Some(m) => {
                let mut text = format!("{at}: processor {:.0}%, memory {:.0}%", m.cpu, m.memory);
                if let Some(c) = m.gpu_temperature {
                    text += &format!(", graphics card {c:.0} °C");
                }
                if !m.busiest.is_empty() {
                    text += &format!(". Busiest: {}", m.busiest);
                }
                text.into()
            }
        }
    });

    // Crashes between the changes, so that one can explain the other.
    let changes = state.changes.iter().map(|c| {
        let since = format!("Some time after {}", fmt::date_time(c.after));
        (c.at, EventRow { when: fmt::date_time(c.at).into(), title: c.what.as_str().into(), detail: since.into(), ..Default::default() })
    });
    let crashes = state.snapshot.deep.crashes.ok().into_iter().flat_map(|log| &log.events).filter(|e| e.kind.is_system()).map(|e| {
        (
            e.at,
            EventRow {
                when: fmt::date_time(e.at).into(),
                title: e.title(&state.snapshot.deep).into(),
                tone: Tone::Critical,
                ..Default::default()
            },
        )
    });
    let mut events: Vec<_> = if state.changes.is_empty() { Vec::new() } else { changes.chain(crashes).collect() };
    events.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    data.set_changes(list(events.into_iter().take(MOST_EVENTS).map(|(_, row)| row).collect()));
}

pub fn show_tools(window: &AppWindow, state: &State) {
    let data = window.global::<Data>();
    const TEXTS: [(&str, &str); 3] = [
        ("Checks", "These only look. They change nothing."),
        ("Repairs", "Run them when a check above finds damage, in this order."),
        ("More tools", "For a particular suspicion."),
    ];
    let mut id = 0;
    let groups = TOOLS.iter().zip(TEXTS).map(|(tools, (title, note))| {
        let rows = tools.iter().map(|tool| {
            let info = tool.info();
            let running = state.running.filter(|(t, _)| t == tool);
            let outcome = state.outcomes.iter().find(|(t, _)| t == tool).map(|(_, o)| o).filter(|_| running.is_none());
            id += 1;
            ToolRow {
                id: id - 1,
                name: info.name.into(),
                purpose: info.purpose.into(),
                changes: info.changes.unwrap_or_default().into(),
                duration: info.duration.into(),
                verb: if info.own_window {
                    "Open"
                } else if tools::REPAIRS.contains(tool) {
                    "Repair"
                } else {
                    "Run"
                }
                .into(),
                takes_volume: info.arguments.contains(&tools::VOLUME),
                state: match (running, outcome) {
                    (Some(_), _) => ToolState::Running,
                    _ if info.needs_admin && !state.snapshot.elevated => ToolState::Blocked,
                    (_, Some(_)) => ToolState::Done,
                    _ => ToolState::Ready,
                },
                progress: running.and_then(|(_, progress)| progress).map_or(-1.0, f32::from),
                result: outcome.map(|o| o.summary.as_str().into()).unwrap_or_default(),
                tone: match outcome.map(|o| o.verdict) {
                    Some(Verdict::Found | Verdict::Failed) => Tone::Warning,
                    _ => Tone::Plain,
                },
            }
        });
        ToolGroup { title: title.into(), note: note.into(), run_all: tools == &tools::CHECKS, tools: list(rows.collect()) }
    });
    data.set_tools(list(groups.collect()));
    data.set_tool_running(state.running.is_some());
    let fixed = state.snapshot.live.volumes.iter().filter(|v| v.kind == VolumeKind::Fixed);
    data.set_volume_names(list(fixed.map(|v| v.mount.as_str().into()).collect()));
}
