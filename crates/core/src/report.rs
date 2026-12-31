//! Reports to keep or share: HTML to read, Markdown to paste into a forum
//! post, CSV for spreadsheets, JSON for scripts.

use crate::brand;
use crate::fmt;
use crate::model::*;
use crate::probe::Probe;
use crate::rules::{Diagnosis, drive_name};
use crate::tools::{Outcome, Tool};
use serde::Serialize;
use std::fmt::Write;

pub struct Report<'a> {
    pub made_at: Unix,
    pub snapshot: &'a Snapshot,
    pub diagnosis: &'a Diagnosis,
    pub tools: &'a [(Tool, Outcome)],
    /// Names and serial numbers were taken out.
    pub anonymous: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Html,
    Markdown,
    Csv,
    Json,
}

type Rows = Vec<(String, String)>;

fn row(label: &str, value: impl Into<String>) -> (String, String) {
    (label.to_owned(), value.into())
}

/// The rows for a check that has a result, or one row saying why it has none.
fn rows<T>(probe: &Probe<T>, make: impl FnOnce(&T) -> Rows) -> Rows {
    match probe.ok() {
        Some(value) => make(value),
        None => vec![row("Not read", probe.reason().unwrap_or_default())],
    }
}

/// The facts, in the order that someone helping would ask for them.
pub fn sections(snapshot: &Snapshot) -> Vec<(&'static str, Rows)> {
    let (live, deep) = (&snapshot.live, &snapshot.deep);
    let mut pc = rows(&deep.hardware, |hw| {
        let mut r = Rows::new();
        if !hw.system_model.is_empty() {
            r.push(row("PC", format!("{} {}", hw.system_maker, hw.system_model).trim()));
        }
        r.push(row("Processor", format!("{} ({} cores, {} threads)", hw.cpu_name, hw.cores, hw.threads)));
        r.push(row("Board", format!("{} {}", hw.board_maker, hw.board_model).trim()));
        r.push(row("BIOS", format!("{} {}", hw.bios_version, hw.bios_date).trim()));
        r.extend(hw.memory.iter().map(|m| (format!("Memory, {}", m.slot), describe_stick(m))));
        r
    });
    pc.extend(live.gpus.iter().map(|g| {
        let memory = g.memory_total.map(|t| format!(", {}", fmt::bytes(t))).unwrap_or_default();
        let driver = if g.driver.is_empty() { String::new() } else { format!(", driver {}", g.driver) };
        row("Graphics", format!("{}{memory}{driver}", g.name))
    }));
    pc.extend(rows(&deep.windows, |w| vec![row("Windows", format!("{} {}, build {}.{}", w.name, w.release, w.build, w.revision))]));
    pc.push(row("Running for", fmt::duration(live.uptime_secs)));

    let mut storage: Rows = live
        .volumes
        .iter()
        .map(|v| (v.mount.clone(), format!("{} free of {}, {}", fmt::bytes(v.free), fmt::bytes(v.total), v.file_system)))
        .collect();
    storage.extend(rows(&deep.drives, |drives| drives.iter().map(|d| (drive_name(d), describe_drive(d))).collect()));

    let crashes = rows(&deep.crashes, |log| {
        let mut r: Rows = log.events.iter().take(25).map(|e| (fmt::date_time(e.at), format!("{}. {}", e.title(deep), e.detail))).collect();
        if r.is_empty() {
            r.push(row("Last days", format!("Nothing recorded in {} days", log.days)));
        }
        r.extend(log.gaps.iter().map(|g| row("Not read", g.as_str())));
        r
    });

    let security = &deep.security;
    let mut protection = rows(&security.antivirus, |list| {
        list.iter().map(|p| row("Antivirus", format!("{}: {}", p.name, if p.active { "on" } else { "off" }))).collect()
    });
    protection.extend(rows(&security.firewall, |list| {
        list.iter().map(|p| (format!("Firewall, {}", p.name), if p.on { "on".into() } else { "off".into() })).collect()
    }));
    protection.extend(rows(&security.encryption, |list| {
        list.iter().map(|v| (format!("Encryption, {}", v.mount), v.state.label().into())).collect()
    }));
    protection.extend(rows(&security.secure_boot, |s| {
        vec![row("Secure Boot", if s.on { "on" } else { "off" }), row("2023 certificates", s.certificates_2023.label())]
    }));
    protection.extend(rows(&deep.updates.history, |list| {
        list.iter().take(10).map(|u| (fmt::date(u.at), format!("{}{}", u.title, if u.succeeded { "" } else { " (failed)" }))).collect()
    }));

    let network = rows(&deep.network, |n| {
        let mut r: Rows = n
            .adapters
            .iter()
            .map(|a| (a.name.clone(), if a.up { format!("connected, {}", fmt::link_speed(a.link_bps)) } else { "not connected".into() }))
            .collect();
        r.push(row("DNS servers", n.dns_servers.join(", ")));
        r.push(row("Internet", yes_no(n.internet_works, "reachable", "not reachable")));
        r.push(row("Name lookup", yes_no(n.dns_works, "works", "fails")));
        r
    });

    let startup = rows(&deep.startup.items, |items| {
        items.iter().map(|i| (i.name.clone(), format!("{}, {}", if i.enabled { "on" } else { "off" }, i.command))).collect()
    });
    let devices = rows(&deep.devices, |list| {
        list.iter().map(|d| (d.name.clone(), format!("code {}: {}", d.code, crate::lookup::device_problem(d.code)))).collect()
    });

    let mut all = vec![
        ("This PC", pc),
        ("Storage", storage),
        ("Crashes", crashes),
        ("Security and updates", protection),
        ("Network", network),
        ("Startup apps", startup),
    ];
    if !devices.is_empty() {
        all.push(("Devices with problems", devices));
    }
    all
}

fn yes_no(value: Option<bool>, yes: &str, no: &str) -> String {
    match value {
        Some(true) => yes.into(),
        Some(false) => no.into(),
        None => "not tested".into(),
    }
}

pub fn describe_stick(m: &MemoryStick) -> String {
    let speed = match (m.running_mts, m.rated_mts) {
        (Some(running), Some(rated)) if running != rated => format!(", {running} MT/s (rated {rated})"),
        (Some(speed), _) | (None, Some(speed)) => format!(", {speed} MT/s"),
        _ => String::new(),
    };
    let name = format!("{} {}", m.maker, m.part);
    format!("{} {}{speed}{}", fmt::bytes(m.size), m.kind, if name.trim().is_empty() { String::new() } else { format!(", {}", name.trim()) })
}

fn describe_drive(d: &Drive) -> String {
    let kind = match d.is_ssd {
        Some(true) => " SSD",
        Some(false) => " hard drive",
        None => "",
    };
    let mut text = format!("{} {}{kind}", fmt::bytes(d.size), d.bus);
    if let Some(t) = d.temperature_c {
        write!(text, ", {t:.0} °C").unwrap();
    }
    match &d.smart {
        Probe::Ok(Smart::Nvme(n)) => write!(
            text,
            ", {} h on, {}% of rated life used, {} written, spare {}% (limit {}%), {} media errors",
            n.power_on_hours,
            n.percentage_used,
            fmt::bytes(n.data_written_bytes),
            n.available_spare,
            n.spare_threshold,
            n.media_errors
        )
        .unwrap(),
        Probe::Ok(Smart::Ata(a)) => {
            if let Some(hours) = a.power_on_hours() {
                write!(text, ", {hours} h on").unwrap();
            }
            for (name, value) in crate::smart::failure_counters(&Smart::Ata(a.clone())) {
                write!(text, ", {value} {name}").unwrap();
            }
        }
        unread => write!(text, ". SMART: {}", unread.reason().unwrap_or_default()).unwrap(),
    }
    text
}

impl Report<'_> {
    fn title(&self) -> String {
        format!("{} report", brand::PRODUCT)
    }

    fn stamp(&self) -> String {
        format!(
            "{}, version {}. {}. {}",
            fmt::date_time(self.made_at),
            brand::VERSION,
            self.diagnosis.coverage(),
            if self.anonymous { "Names and serial numbers were removed." } else { "Contains names and serial numbers." }
        )
    }

    pub fn write(&self, format: Format) -> String {
        match format {
            Format::Html => self.html(),
            Format::Markdown => self.markdown(),
            Format::Csv => self.csv(),
            Format::Json => self.json(),
        }
    }

    /// Fits a forum post: findings, then the facts in one collapsed block.
    fn markdown(&self) -> String {
        let mut out = format!("**{}**\n\n{}\n", self.diagnosis.headline(), self.stamp());
        for f in &self.diagnosis.findings {
            write!(out, "\n- **{}** ({})\n", md(&f.title), f.severity.label()).unwrap();
            for line in &f.evidence {
                writeln!(out, "  - {}", md(line)).unwrap();
            }
        }
        for (tool, outcome) in self.tools {
            write!(out, "\n- {}: {}\n", tool.info().name, md(&outcome.summary)).unwrap();
        }
        for (title, rows) in sections(self.snapshot).iter().filter(|(title, _)| *title != "Startup apps") {
            write!(out, "\n**{title}**\n\n").unwrap();
            for (label, value) in rows {
                writeln!(out, "- {}: {}", md(label.trim_end_matches(':')), md(value)).unwrap();
            }
        }
        out
    }

    fn csv(&self) -> String {
        let mut out = String::from("Section,Item,Value\r\n");
        let mut line = |cells: [&str; 3]| out.push_str(&(cells.map(csv_cell).join(",") + "\r\n"));
        line(["Report", "Made", &self.stamp()]);
        for f in &self.diagnosis.findings {
            line(["Finding", &format!("{}: {}", f.severity.label(), f.title), &f.evidence.join("; ")]);
        }
        for (check, reason) in &self.diagnosis.unread {
            line(["Not read", check, reason]);
        }
        for (tool, outcome) in self.tools {
            line(["Tool", tool.info().name, &outcome.summary]);
        }
        for (title, rows) in sections(self.snapshot) {
            for (label, value) in rows {
                line([title, &label, &value]);
            }
        }
        out
    }

    fn json(&self) -> String {
        #[derive(Serialize)]
        struct Output<'a> {
            app: &'a str,
            version: &'a str,
            made_at: Unix,
            anonymous: bool,
            diagnosis: &'a Diagnosis,
            snapshot: &'a Snapshot,
        }
        serde_json::to_string_pretty(&Output {
            app: brand::PRODUCT,
            version: brand::VERSION,
            made_at: self.made_at,
            anonymous: self.anonymous,
            diagnosis: self.diagnosis,
            snapshot: self.snapshot,
        })
        .unwrap_or_default()
    }

    fn html(&self) -> String {
        let mut body = String::new();
        write!(body, "<h1>{}</h1><p class=stamp>{}</p>", esc(&self.diagnosis.headline()), esc(&self.stamp())).unwrap();
        for f in &self.diagnosis.findings {
            let evidence: String = f.evidence.iter().map(|e| format!("<li>{}</li>", esc(e))).collect();
            write!(
                body,
                "<section class=\"f s{}\"><p class=sev>{}</p><h2>{}</h2><p>{}</p><p><b>What to do:</b> {}</p><ul>{evidence}</ul></section>",
                f.severity as u8,
                f.severity.label(),
                esc(&f.title),
                esc(&f.detail),
                esc(&f.action)
            )
            .unwrap();
        }
        let mut table = |title: &str, rows: &[(String, String)]| {
            let rows: String =
                rows.iter().map(|(k, v)| format!("<tr><th>{}</th><td>{}</td></tr>", esc(k), esc(v).replace('\n', "<br>"))).collect();
            write!(body, "<h2>{}</h2><table>{rows}</table>", esc(title)).unwrap();
        };
        if !self.diagnosis.unread.is_empty() {
            table("Not checked", &self.diagnosis.unread);
        }
        if !self.tools.is_empty() {
            table("Windows tools", &self.tools.iter().map(|(t, o)| row(t.info().name, o.summary.as_str())).collect::<Rows>());
        }
        for (title, rows) in sections(self.snapshot) {
            table(title, &rows);
        }
        format!(
            "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content=\"width=device-width\"><title>{}</title><style>{STYLE}</style><main>{body}</main></html>",
            esc(&self.title())
        )
    }
}

const STYLE: &str = "\
:root{color-scheme:light dark;--line:#d5dade;--dim:#5a666e;--warn:#8f5300;--bad:#b3261e}\
@media(prefers-color-scheme:dark){:root{--line:#333d44;--dim:#9aa7b0;--warn:#f0b357;--bad:#ff8b80}}\
body{font:15px/1.5 'Segoe UI Variable Text','Segoe UI',system-ui,sans-serif;margin:0}\
main{max-width:860px;margin:auto;padding:40px 24px}\
h1{font-size:28px;margin:0}h2{font-size:17px;margin:32px 0 8px}\
.stamp,.sev{color:var(--dim)}.sev{margin:0;font-size:13px}\
.f{border-top:1px solid var(--line);padding-top:16px;margin:24px 0}.f h2{margin:0}.sev{font-weight:600}.s1 .sev{color:var(--warn)}.s2 .sev{color:var(--bad)}\
table{border-collapse:collapse;width:100%}th,td{border-top:1px solid var(--line);padding:6px 12px 6px 0;text-align:left;vertical-align:top;overflow-wrap:anywhere}\
th{width:32%;font-weight:400;color:var(--dim)}";

fn esc(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn md(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '*' | '_' | '`' | '[' | ']' | '<' | '>' | '\\' | '|' | '#') {
            out.push('\\');
        }
        out.push(if c == '\n' { ' ' } else { c });
    }
    out
}

/// Quotes a cell, and defuses text that a spreadsheet would run as a formula.
fn csv_cell(text: &str) -> String {
    let risky = text.starts_with(['=', '+', '-', '@', '\t', '\r']);
    format!("\"{}{}\"", if risky { "'" } else { "" }, text.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rules, settings::Settings};

    fn hostile() -> Snapshot {
        Snapshot {
            live: Live {
                volumes: vec![Volume { mount: "C:".into(), total: 500 << 30, free: 1 << 30, is_system: true, ..Default::default() }],
                ..Default::default()
            },
            deep: Deep {
                startup: Startup {
                    items: Probe::Ok(vec![StartupItem {
                        name: "=cmd|x".into(),
                        command: "<script>alert(1)</script>".into(),
                        enabled: true,
                        ..Default::default()
                    }]),
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn names_from_the_pc_cannot_break_out_of_a_report() {
        let snapshot = hostile();
        let diagnosis = rules::diagnose(&snapshot, &Settings::default(), &[], 1_798_700_000);
        let report = Report { made_at: 1_798_700_000, snapshot: &snapshot, diagnosis: &diagnosis, tools: &[], anonymous: true };
        let html = report.html();
        assert!(html.contains("C: has almost no space left"));
        assert!(!html.contains("<script>") && html.contains("&lt;script&gt;"));
        assert!(report.csv().contains("\"'=cmd|x\""));
        assert!(report.markdown().contains("**Needs") || report.markdown().contains("Act now"));
        let json: serde_json::Value = serde_json::from_str(&report.json()).unwrap();
        assert_eq!(json["diagnosis"]["findings"][0]["severity"], "critical");
        assert_eq!(json["snapshot"]["deep"]["network"]["status"], "pending");
    }

    #[test]
    fn unread_checks_are_spelled_out() {
        let snapshot =
            Snapshot { deep: Deep { drives: Probe::NeedsAdmin("SMART data".into()), ..Default::default() }, ..Default::default() };
        let storage = &sections(&snapshot)[1].1;
        assert_eq!(storage[0], row("Not read", "Needs administrator rights: SMART data"));
    }
}
