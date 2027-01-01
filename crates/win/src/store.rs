//! What the app keeps on this PC, all in one folder that the user can delete.

use sentinal_core::brand;
use sentinal_core::fmt;
use sentinal_core::history::{self, Change, DriveCounters, Inventory, Minute};
use sentinal_core::model::Deep;
use sentinal_core::rules::{Growth, drive_name};
use sentinal_core::settings::Settings;
use serde_json::{from_str, to_string};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

const SETTINGS: &str = "settings.json";
const LOAD: &str = "load.jsonl";
const COUNTERS: &str = "drives.json";
const INVENTORY: &str = "inventory.json";
const CHANGES: &str = "changes.jsonl";
const KEEP_CHANGES: usize = 500;

#[derive(Clone)]
pub struct Store(PathBuf);

impl Store {
    pub fn open() -> Option<Self> {
        let folder = PathBuf::from(std::env::var_os("APPDATA")?).join(brand::DATA_DIR);
        fs::create_dir_all(&folder).ok()?;
        Some(Self(folder))
    }

    pub fn folder(&self) -> &Path {
        &self.0
    }

    fn read(&self, name: &str) -> String {
        // A power cut can leave garbage in the last block. It costs the lines
        // it hit, not the file.
        String::from_utf8_lossy(&fs::read(self.0.join(name)).unwrap_or_default()).into_owned()
    }

    /// Writes beside the old file and then swaps, so a crash leaves one of the two.
    fn write(&self, name: &str, content: &str) {
        let (target, draft) = (self.0.join(name), self.0.join(format!("{name}.new")));
        let written = fs::File::create(&draft).and_then(|mut file| {
            file.write_all(content.as_bytes())?;
            file.sync_all()
        });
        if written.is_ok() {
            let _ = fs::rename(draft, target);
        }
    }

    fn append(&self, name: &str, lines: &str) {
        if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(self.0.join(name)) {
            let _ = file.write_all(lines.as_bytes());
        }
    }

    pub fn settings(&self) -> Settings {
        Settings::from_json(&self.read(SETTINGS))
    }

    pub fn save_settings(&self, settings: &Settings) {
        self.write(SETTINGS, &to_string(settings).unwrap_or_default());
    }

    /// The last three days, oldest first. Drops what is older.
    pub fn load_history(&self) -> Vec<Minute> {
        let oldest = fmt::now() - history::KEEP_SECS;
        let mut minutes: Vec<Minute> = history::parse_lines(&self.read(LOAD));
        minutes.retain(|m| m.at >= oldest);
        self.write(LOAD, &minutes.iter().map(history::to_line).collect::<String>());
        minutes
    }

    pub fn add_minute(&self, minute: &Minute) {
        self.append(LOAD, &history::to_line(minute));
    }

    pub fn changes(&self) -> Vec<Change> {
        history::parse_lines(&self.read(CHANGES))
    }

    /// Compares a finished scan with the previous one and remembers it.
    pub fn remember(&self, deep: &Deep) -> Vec<Growth> {
        let now = fmt::now();
        let mut counters: DriveCounters = from_str(&self.read(COUNTERS)).unwrap_or_default();
        let growth = counters.update(deep, now);
        self.write(COUNTERS, &to_string(&counters).unwrap_or_default());

        let new = inventory(deep);
        if let Ok(old) = from_str::<Inventory>(&self.read(INVENTORY)) {
            let found = history::changes(&old, &new);
            if !found.is_empty() {
                let mut all = self.changes();
                all.extend(found);
                let from = all.len().saturating_sub(KEEP_CHANGES);
                self.write(CHANGES, &all[from..].iter().map(history::to_line).collect::<String>());
            }
        }
        self.write(INVENTORY, &to_string(&new).unwrap_or_default());
        growth
    }

    /// Deletes everything except the settings.
    pub fn clear_history(&self) {
        for name in [LOAD, COUNTERS, INVENTORY, CHANGES] {
            let _ = fs::remove_file(self.0.join(name));
        }
    }
}

pub fn inventory(deep: &Deep) -> Inventory {
    Inventory {
        at: fmt::now(),
        windows: deep.windows.ok().map(|w| format!("{} {}.{}", w.release, w.build, w.revision)).unwrap_or_default(),
        bios: deep.hardware.ok().map(|h| h.bios_version.clone()).unwrap_or_default(),
        drivers: drivers(),
        programs: programs(),
        startup: deep.startup.items.ok().into_iter().flatten().filter(|i| i.enabled).map(|i| (i.name.clone(), String::new())).collect(),
        drives: deep.drives.ok().into_iter().flatten().filter(|d| d.bus != "USB").map(|d| (drive_name(d), d.firmware.clone())).collect(),
    }
}

/// Drivers that did not come with Windows. Those change with Windows itself.
fn drivers() -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let Ok(classes) = LOCAL_MACHINE.open(r"SYSTEM\CurrentControlSet\Control\Class") else { return found };
    for class in children(&classes) {
        for device in children(&class) {
            let text = |name| device.get_string(name).unwrap_or_default();
            let (name, maker) = (text("DriverDesc"), text("ProviderName"));
            if !name.is_empty() && maker != "Microsoft" {
                found.insert(name, text("DriverVersion"));
            }
        }
    }
    found
}

fn programs() -> BTreeMap<String, String> {
    const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    const UNINSTALL_32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    let mut found = BTreeMap::new();
    for (root, path) in [(LOCAL_MACHINE, UNINSTALL), (LOCAL_MACHINE, UNINSTALL_32), (CURRENT_USER, UNINSTALL)] {
        let Ok(key) = root.open(path) else { continue };
        for program in children(&key) {
            let hidden = program.get_u32("SystemComponent").is_ok_and(|v| v == 1) || program.get_string("ParentKeyName").is_ok();
            if let (false, Ok(name)) = (hidden, program.get_string("DisplayName")) {
                found.insert(name, program.get_string("DisplayVersion").unwrap_or_default());
            }
        }
    }
    found
}

fn children(key: &Key) -> Vec<Key> {
    key.keys().into_iter().flatten().filter_map(|name| key.open(name).ok()).collect()
}
