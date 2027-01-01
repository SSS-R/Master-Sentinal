//! What the app remembers between runs: load over the last three days, the
//! drives' failure counters, and what changed on the PC.

use crate::model::{Deep, Live, Unix};
use crate::rules::Growth;
use crate::smart;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const KEEP_SECS: i64 = 72 * 3600;
const COUNTER_WINDOW_SECS: i64 = 30 * 86_400;

/// One minute of load.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Minute {
    pub at: Unix,
    pub cpu: f32,
    pub memory: f32,
    pub gpu: Option<f32>,
    pub gpu_temperature: Option<f32>,
    pub down: f64,
    pub up: f64,
    /// The program that used the most CPU.
    pub busiest: String,
}

/// Gathers readings into minutes.
#[derive(Default)]
pub struct Recorder {
    pending: Vec<Live>,
}

impl Recorder {
    /// Returns a finished minute when `live` starts a new one.
    pub fn add(&mut self, live: &Live) -> Option<Minute> {
        let new_minute = self.pending.first().is_some_and(|first| live.at / 60 != first.at / 60);
        let done = new_minute.then(|| summarize(&std::mem::take(&mut self.pending)));
        self.pending.push(live.clone());
        done
    }
}

fn mean(values: impl Iterator<Item = f32>) -> Option<f32> {
    let (sum, count) = values.fold((0.0, 0u32), |(s, n), v| (s + v, n + 1));
    (count > 0).then(|| sum / count as f32)
}

fn summarize(readings: &[Live]) -> Minute {
    let gpu = |field: fn(&crate::model::GpuLoad) -> Option<f32>| {
        mean(readings.iter().filter_map(|r| r.gpus.iter().filter_map(field).reduce(f32::max)))
    };
    let mut programs: BTreeMap<&str, f32> = BTreeMap::new();
    for program in readings.iter().flat_map(|r| &r.top_cpu) {
        *programs.entry(&program.name).or_default() += program.cpu;
    }
    let count = readings.len() as f64;
    Minute {
        at: readings[0].at / 60 * 60,
        cpu: mean(readings.iter().map(|r| r.cpu.total)).unwrap_or(0.0),
        memory: mean(readings.iter().map(|r| r.memory.used_percent())).unwrap_or(0.0),
        gpu: gpu(|g| g.load),
        gpu_temperature: gpu(|g| g.temperature_c),
        down: readings.iter().map(|r| r.net.down).sum::<f64>() / count,
        up: readings.iter().map(|r| r.net.up).sum::<f64>() / count,
        busiest: programs.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|(name, _)| name.to_owned()).unwrap_or_default(),
    }
}

/// One JSON object per line, so that a cut-off last line costs one minute.
pub fn parse_lines<T: serde::de::DeserializeOwned>(text: &str) -> Vec<T> {
    text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

pub fn to_line<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_default() + "\n"
}

// ----------------------------------------------------------- drive counters

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DriveCounters(BTreeMap<String, Vec<CounterReading>>);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct CounterReading {
    at: Unix,
    counters: Vec<(String, u64)>,
}

impl DriveCounters {
    /// Stores today's counters, and reports the ones that rose within a month.
    pub fn update(&mut self, deep: &Deep, now: Unix) -> Vec<Growth> {
        let mut growth = Vec::new();
        for drive in deep.drives.ok().into_iter().flatten().filter(|d| !d.serial.is_empty()) {
            let Some(smart) = drive.smart.ok() else { continue };
            let counters: Vec<_> = smart::failure_counters(smart).into_iter().map(|(name, value)| (name.to_owned(), value)).collect();
            let readings = self.0.entry(drive.serial.clone()).or_default();
            readings.retain(|r| now - r.at <= COUNTER_WINDOW_SECS);
            for (name, value) in &counters {
                let earlier = readings.iter().find_map(|r| {
                    let (_, old) = r.counters.iter().find(|(n, _)| n == name)?;
                    (old < value).then_some((r.at, *old))
                });
                if let Some((since, from)) = earlier {
                    growth.push(Growth { drive: drive.serial.clone(), counter: name.clone(), from, to: *value, since });
                }
            }
            if readings.last().is_none_or(|last| last.at / 86_400 != now / 86_400 || last.counters != counters) {
                readings.push(CounterReading { at: now, counters });
            }
        }
        growth
    }
}

// ------------------------------------------------------------- what changed

/// The things worth comparing from one day to the next.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Inventory {
    pub at: Unix,
    pub windows: String,
    pub bios: String,
    /// Name to version.
    pub drivers: BTreeMap<String, String>,
    pub programs: BTreeMap<String, String>,
    pub startup: BTreeMap<String, String>,
    pub drives: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// When this app noticed it.
    pub at: Unix,
    /// When it last looked before that. The change happened in between.
    pub after: Unix,
    pub what: String,
}

pub fn changes(old: &Inventory, new: &Inventory) -> Vec<Change> {
    let mut found = Vec::new();
    let mut note = |what: String| found.push(Change { at: new.at, after: old.at, what });
    for (label, before, now) in [("Windows", &old.windows, &new.windows), ("BIOS", &old.bios, &new.bios)] {
        if before != now && !before.is_empty() && !now.is_empty() {
            note(format!("{label} went from {before} to {now}"));
        }
    }
    for (label, before, now) in [
        ("Driver", &old.drivers, &new.drivers),
        ("Program", &old.programs, &new.programs),
        ("Startup app", &old.startup, &new.startup),
        ("Drive", &old.drives, &new.drives),
    ] {
        // An empty side means that the list could not be read, not that
        // everything was removed.
        if before.is_empty() || now.is_empty() {
            continue;
        }
        for (name, version) in now {
            match before.get(name) {
                None => note(format!("{label} added: {}", with_version(name, version))),
                Some(was) if was != version => {
                    note(format!("{label} changed: {name}, from {} to {}", or_unknown(was), or_unknown(version)))
                }
                Some(_) => {}
            }
        }
        for (name, version) in before.iter().filter(|(name, _)| !now.contains_key(*name)) {
            note(format!("{label} removed: {}", with_version(name, version)));
        }
    }
    found
}

fn with_version(name: &str, version: &str) -> String {
    if version.is_empty() { name.to_owned() } else { format!("{name} ({version})") }
}

fn or_unknown(version: &str) -> &str {
    if version.is_empty() { "an unknown version" } else { version }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use crate::probe::Probe;

    #[test]
    fn readings_become_minutes() {
        let mut recorder = Recorder::default();
        let reading = |at, cpu, name: &str| Live {
            at,
            cpu: CpuLoad { total: cpu, ..Default::default() },
            top_cpu: vec![ProcessUsage { name: name.into(), cpu, ..Default::default() }],
            ..Default::default()
        };
        assert_eq!(recorder.add(&reading(120, 10.0, "a.exe")), None);
        assert_eq!(recorder.add(&reading(130, 90.0, "game.exe")), None);
        let minute = recorder.add(&reading(181, 1.0, "a.exe")).unwrap();
        assert_eq!((minute.at, minute.cpu, minute.busiest.as_str()), (120, 50.0, "game.exe"));
        let text = to_line(&minute) + "{\"at\": 1, \"cp";
        assert_eq!(parse_lines::<Minute>(&text), vec![minute]);
    }

    #[test]
    fn rising_counters_are_noticed_within_a_month() {
        let deep = |errors| Deep {
            drives: Probe::Ok(vec![Drive {
                serial: "S1".into(),
                smart: Probe::Ok(Smart::Nvme(NvmeHealth { media_errors: errors, ..Default::default() })),
                ..Default::default()
            }]),
            ..Default::default()
        };
        const DAY: i64 = 86_400;
        let mut counters = DriveCounters::default();
        assert!(counters.update(&deep(2), 0).is_empty());
        assert!(counters.update(&deep(2), DAY).is_empty());
        let growth = counters.update(&deep(5), 3 * DAY);
        assert_eq!((growth[0].from, growth[0].to, growth[0].since), (2, 5, 0));
        assert!(counters.update(&deep(5), 40 * DAY).is_empty(), "old damage that has stopped growing goes quiet");
    }

    #[test]
    fn differences_between_two_days() {
        let map = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();
        let old = Inventory {
            at: 1,
            windows: "26200.1".into(),
            drivers: map(&[("NVIDIA GeForce RTX 3060 Ti", "32.0.15.1"), ("Realtek LAN", "1")]),
            programs: map(&[("Tool", "1.0")]),
            startup: map(&[("Steam", "")]),
            ..Default::default()
        };
        let new = Inventory {
            at: 2,
            windows: "26200.2".into(),
            drivers: map(&[("NVIDIA GeForce RTX 3060 Ti", "32.0.15.2"), ("Realtek LAN", "1")]),
            programs: map(&[("Tool", "1.0"), ("Overlay", "3")]),
            ..Default::default()
        };
        let what: Vec<_> = changes(&old, &new).into_iter().map(|c| c.what).collect();
        assert_eq!(
            what,
            [
                "Windows went from 26200.1 to 26200.2",
                "Driver changed: NVIDIA GeForce RTX 3060 Ti, from 32.0.15.1 to 32.0.15.2",
                "Program added: Overlay (3)",
            ]
        );
        assert!(changes(&new, &new).is_empty());
    }
}
