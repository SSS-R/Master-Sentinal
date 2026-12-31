//! What the collectors read. Plain data with no Windows types, so that the
//! rules, reports and tests run anywhere.

use crate::probe::Probe;
use serde::{Deserialize, Serialize};

/// Seconds since 1970, UTC.
pub type Unix = i64;

// ---------------------------------------------------------------- live tier

/// Cheap numbers read every couple of seconds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Live {
    pub at: Unix,
    pub cpu: CpuLoad,
    pub memory: Memory,
    pub gpus: Vec<GpuLoad>,
    pub volumes: Vec<Volume>,
    pub net: NetRate,
    pub top_cpu: Vec<ProcessUsage>,
    pub top_memory: Vec<ProcessUsage>,
    pub process_count: u32,
    /// What this app itself uses.
    pub own_memory: u64,
    pub uptime_secs: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CpuLoad {
    /// 0 to 100 across all cores.
    pub total: f32,
    /// Average over the last minute. The rules use this one, because every
    /// healthy PC touches 100% for a moment.
    pub minute_average: Option<f32>,
    pub per_core: Vec<f32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    pub total: u64,
    pub available: u64,
    pub commit_used: u64,
    pub commit_limit: u64,
}

impl Memory {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }
    pub fn used_percent(&self) -> f32 {
        percent(self.used(), self.total)
    }
    pub fn commit_percent(&self) -> f32 {
        percent(self.commit_used, self.commit_limit)
    }
}

pub fn percent(part: u64, whole: u64) -> f32 {
    if whole == 0 { 0.0 } else { (part as f64 / whole as f64 * 100.0) as f32 }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GpuLoad {
    pub name: String,
    pub load: Option<f32>,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
    pub temperature_c: Option<f32>,
    pub driver: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolumeKind {
    #[default]
    Fixed,
    Removable,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Volume {
    /// `C:`
    pub mount: String,
    pub label: String,
    pub file_system: String,
    pub total: u64,
    pub free: u64,
    pub kind: VolumeKind,
    pub is_system: bool,
}

impl Volume {
    pub fn used_percent(&self) -> f32 {
        percent(self.total.saturating_sub(self.free), self.total)
    }
    pub fn free_percent(&self) -> f32 {
        percent(self.free, self.total)
    }
}

/// Bytes per second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NetRate {
    pub down: f64,
    pub up: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProcessUsage {
    pub name: String,
    pub count: u32,
    /// Share of the whole CPU, 0 to 100.
    pub cpu: f32,
    pub memory: u64,
}

// ---------------------------------------------------------------- deep tier

/// Slower checks, read at start and on request.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Deep {
    pub hardware: Probe<Hardware>,
    pub windows: Probe<WindowsInfo>,
    pub drives: Probe<Vec<Drive>>,
    pub crashes: Probe<CrashLog>,
    pub memory_test: Probe<Option<MemoryTest>>,
    pub network: Probe<Network>,
    pub security: Security,
    pub startup: Startup,
    pub updates: Updates,
    pub devices: Probe<Vec<DeviceProblem>>,
    pub displays: Probe<Vec<Display>>,
    pub battery: Probe<Option<Battery>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hardware {
    pub computer_name: String,
    pub cpu_name: String,
    pub cores: u32,
    pub threads: u32,
    pub base_clock_mhz: u32,
    pub board_maker: String,
    pub board_model: String,
    pub board_serial: String,
    pub system_maker: String,
    pub system_model: String,
    pub bios_maker: String,
    pub bios_version: String,
    pub bios_date: String,
    pub is_laptop: bool,
    pub memory_slots: u32,
    pub memory: Vec<MemoryStick>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MemoryStick {
    pub slot: String,
    pub size: u64,
    pub kind: String,
    /// What the module says it can do, MT/s.
    pub rated_mts: Option<u32>,
    /// What the board runs it at, MT/s.
    pub running_mts: Option<u32>,
    pub maker: String,
    pub part: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowsInfo {
    /// `Windows 11 Pro`
    pub name: String,
    /// `25H2`
    pub release: String,
    pub build: u32,
    pub revision: u32,
    pub edition_id: String,
    pub installed_at: Option<Unix>,
    pub fast_startup: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Drive {
    pub index: u32,
    pub model: String,
    pub serial: String,
    pub firmware: String,
    pub size: u64,
    pub bus: String,
    /// `None` when the drive does not say.
    pub is_ssd: Option<bool>,
    /// Letters of the volumes on this drive.
    pub mounts: Vec<String>,
    /// Windows' own verdict: `Healthy`, `Warning`, `Unhealthy`.
    pub windows_status: Option<String>,
    pub temperature_c: Option<f32>,
    pub smart: Probe<Smart>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Smart {
    Nvme(NvmeHealth),
    Ata(AtaHealth),
}

/// NVMe log page 02h, decoded.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NvmeHealth {
    pub critical_warning: u8,
    pub temperature_c: Option<f32>,
    pub available_spare: u8,
    pub spare_threshold: u8,
    pub percentage_used: u8,
    pub data_read_bytes: u64,
    pub data_written_bytes: u64,
    pub power_cycles: u64,
    pub power_on_hours: u64,
    pub unsafe_shutdowns: u64,
    pub media_errors: u64,
    pub error_log_entries: u64,
    pub warning_temp_minutes: u32,
    pub critical_temp_minutes: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AtaHealth {
    pub attributes: Vec<AtaAttribute>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AtaAttribute {
    pub id: u8,
    pub name: String,
    pub current: u8,
    pub worst: u8,
    /// 0 when the drive publishes none.
    pub threshold: u8,
    /// The 48-bit raw counter.
    pub raw: u64,
    /// The maker marks this one as predicting failure.
    pub pre_fail: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CrashLog {
    pub days: u32,
    /// Newest first.
    pub events: Vec<CrashEvent>,
    /// Logs that could not be read, so that silence is not mistaken for health.
    pub gaps: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrashKind {
    BlueScreen,
    PowerLoss,
    HeldPowerButton,
    HardwareError,
    CorrectedHardwareError,
    GpuReset,
    DiskError,
    FileSystemError,
    AppCrash,
    AppHang,
}

impl CrashKind {
    pub fn label(self) -> &'static str {
        match self {
            CrashKind::BlueScreen => "Blue screen",
            CrashKind::PowerLoss => "Sudden power-off or freeze",
            CrashKind::HeldPowerButton => "Forced off with the power button",
            CrashKind::HardwareError => "Hardware error",
            CrashKind::CorrectedHardwareError => "Hardware error (corrected)",
            CrashKind::GpuReset => "Graphics driver reset",
            CrashKind::DiskError => "Drive error",
            CrashKind::FileSystemError => "File system damage",
            CrashKind::AppCrash => "App crash",
            CrashKind::AppHang => "App stopped responding",
        }
    }
    /// The whole PC went down, not only one program.
    pub fn is_system(self) -> bool {
        matches!(self, CrashKind::BlueScreen | CrashKind::PowerLoss | CrashKind::HeldPowerButton)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrashEvent {
    pub at: Unix,
    pub kind: CrashKind,
    /// The app, the drive or the stop code. Empty when it is the whole PC.
    pub subject: String,
    pub detail: String,
    /// `System / Microsoft-Windows-WER-SystemErrorReporting / 1001`
    pub source: String,
    pub stop_code: Option<u32>,
}

impl CrashEvent {
    pub fn title(&self) -> String {
        if self.subject.is_empty() { self.kind.label().into() } else { format!("{}: {}", self.kind.label(), self.subject) }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MemoryTest {
    pub at: Unix,
    pub passed: Option<bool>,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Network {
    pub adapters: Vec<Adapter>,
    pub gateways: Vec<String>,
    pub dns_servers: Vec<String>,
    pub dns_works: Option<bool>,
    pub internet_works: Option<bool>,
    pub gateway_ms: Option<u32>,
    pub internet_ms: Option<u32>,
    /// The answers above come from a test the user asked for. Until then they
    /// are what Windows already knew, and nothing was sent.
    pub tested: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Adapter {
    pub name: String,
    pub description: String,
    pub up: bool,
    pub kind: String,
    pub link_bps: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Security {
    pub antivirus: Probe<Vec<AntivirusProduct>>,
    pub defender: Probe<Defender>,
    pub firewall: Probe<Vec<FirewallProfile>>,
    pub encryption: Probe<Vec<EncryptedVolume>>,
    pub secure_boot: Probe<SecureBoot>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AntivirusProduct {
    pub name: String,
    pub active: bool,
    pub up_to_date: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Defender {
    pub antivirus_on: Option<bool>,
    pub real_time_on: Option<bool>,
    pub signature_age_days: Option<u32>,
    /// `Normal`, `Passive Mode`, ...
    pub mode: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FirewallProfile {
    pub name: String,
    pub on: bool,
    /// The profile that applies to the current network.
    pub in_use: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Encryption {
    On,
    Off,
    InProgress,
    Suspended,
    #[default]
    Unknown,
}

impl Encryption {
    pub fn label(self) -> &'static str {
        match self {
            Encryption::On => "on",
            Encryption::Off => "off",
            Encryption::InProgress => "in progress",
            Encryption::Suspended => "paused",
            Encryption::Unknown => "not stated",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EncryptedVolume {
    pub mount: String,
    pub state: Encryption,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CertUpdate {
    Updated,
    InProgress,
    NotStarted,
    #[default]
    Unknown,
}

impl CertUpdate {
    pub fn label(self) -> &'static str {
        match self {
            CertUpdate::Updated => "installed",
            CertUpdate::InProgress => "update started, not finished",
            CertUpdate::NotStarted => "not installed",
            CertUpdate::Unknown => "not stated by Windows",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SecureBoot {
    pub on: bool,
    pub certificates_2023: CertUpdate,
    pub update_error: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Startup {
    pub items: Probe<Vec<StartupItem>>,
    pub services: Probe<Vec<Service>>,
    pub boot: Probe<Boot>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StartupItem {
    pub name: String,
    pub command: String,
    /// The program inside `command`, when it could be worked out.
    pub path: Option<String>,
    pub location: String,
    pub enabled: bool,
    pub publisher: String,
    pub file_missing: bool,
}

/// An automatic service that should be running and is not.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Service {
    pub name: String,
    pub display_name: String,
    pub exit_code: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Boot {
    pub at: Unix,
    pub total_ms: u64,
    pub main_path_ms: u64,
    /// (name, milliseconds), slowest first.
    pub slow_parts: Vec<(String, u64)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Updates {
    pub services: Probe<Vec<UpdateService>>,
    pub restart_pending: Probe<bool>,
    pub history: Probe<Vec<InstalledUpdate>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateService {
    pub name: String,
    pub running: bool,
    pub disabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InstalledUpdate {
    pub at: Unix,
    pub title: String,
    pub succeeded: bool,
    pub error: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceProblem {
    pub name: String,
    pub code: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Display {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
    /// Best rate at the current resolution.
    pub max_refresh_hz: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Battery {
    pub charge_percent: Option<u8>,
    pub on_mains: bool,
    pub design_mwh: u32,
    pub full_mwh: u32,
    pub cycles: Option<u32>,
}

impl Battery {
    pub fn health_percent(&self) -> Option<f32> {
        (self.design_mwh > 0 && self.full_mwh > 0).then(|| percent(self.full_mwh as u64, self.design_mwh as u64).min(100.0))
    }
}

impl Deep {
    /// Ends the wait for checks that never answered.
    pub fn give_up(&mut self, reason: &str) {
        fn end<T>(probe: &mut Probe<T>, reason: &str) {
            if probe.is_pending() {
                *probe = Probe::Failed(reason.to_owned());
            }
        }
        end(&mut self.hardware, reason);
        end(&mut self.windows, reason);
        end(&mut self.drives, reason);
        end(&mut self.crashes, reason);
        end(&mut self.memory_test, reason);
        end(&mut self.network, reason);
        end(&mut self.security.antivirus, reason);
        end(&mut self.security.defender, reason);
        end(&mut self.security.firewall, reason);
        end(&mut self.security.encryption, reason);
        end(&mut self.security.secure_boot, reason);
        end(&mut self.startup.items, reason);
        end(&mut self.startup.services, reason);
        end(&mut self.startup.boot, reason);
        end(&mut self.updates.services, reason);
        end(&mut self.updates.restart_pending, reason);
        end(&mut self.updates.history, reason);
        end(&mut self.devices, reason);
        end(&mut self.displays, reason);
        end(&mut self.battery, reason);
    }
}

/// Everything known at one moment.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub elevated: bool,
    pub live: Live,
    pub deep: Deep,
}
