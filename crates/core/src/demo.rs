//! A made-up PC with a few problems, for screenshots, for working on the
//! screens without Windows, and for tests that want a full reading.

use crate::history::{Change, Minute};
use crate::model::*;
use crate::probe::Probe;

const DAY: i64 = 86_400;
const GIB: u64 = 1 << 30;

pub fn snapshot(now: Unix) -> Snapshot {
    Snapshot { elevated: false, live: live(now, 0), deep: deep(now) }
}

/// `step` moves the numbers a little, so that charts have a shape.
pub fn live(now: Unix, step: u32) -> Live {
    let wave = |period: f32, low: f32, high: f32| {
        let x = step as f32;
        let mix = ((x / period).sin() + (x / (period * 0.37)).sin() * 0.4 + (x / (period * 0.11)).sin() * 0.2) / 1.6;
        low + (high - low) * (mix + 1.0) / 2.0
    };
    let process = |name: &str, count, cpu, mib: u64| ProcessUsage { name: name.into(), count, cpu, memory: mib << 20 };
    let cpu = wave(9.0, 8.0, 46.0);
    Live {
        at: now,
        cpu: CpuLoad {
            total: cpu,
            minute_average: Some(24.0),
            per_core: (0..12).map(|core| (cpu * (0.4 + (core * 7 % 12) as f32 / 9.0) + (core * step % 9) as f32).min(100.0)).collect(),
        },
        memory: Memory {
            total: 32 * GIB,
            available: (wave(40.0, 13.0, 15.0) * GIB as f32) as u64,
            commit_used: 24 * GIB,
            commit_limit: 48 * GIB,
        },
        gpus: vec![GpuLoad {
            name: "NVIDIA GeForce RTX 3060 Ti".into(),
            load: Some(wave(14.0, 2.0, 38.0)),
            memory_used: Some(2 * GIB + 300 * (1 << 20)),
            memory_total: Some(8 * GIB),
            temperature_c: Some(wave(50.0, 46.0, 55.0)),
            driver: "32.0.15.8157".into(),
        }],
        volumes: vec![
            Volume {
                mount: "C:".into(),
                label: "Windows".into(),
                file_system: "NTFS".into(),
                total: 931 * GIB,
                free: 214 * GIB,
                kind: VolumeKind::Fixed,
                is_system: true,
            },
            Volume {
                mount: "D:".into(),
                label: "Games".into(),
                file_system: "NTFS".into(),
                total: 1863 * GIB,
                free: 702 * GIB,
                kind: VolumeKind::Fixed,
                is_system: false,
            },
        ],
        net: NetRate { down: wave(6.0, 20_000.0, 2_400_000.0) as f64, up: wave(8.0, 4_000.0, 180_000.0) as f64 },
        top_cpu: vec![
            process("Code.exe", 14, 9.4, 1830),
            process("chrome.exe", 31, 6.1, 3950),
            process("Discord.exe", 6, 1.2, 610),
            process("dwm.exe", 1, 0.9, 240),
            process("explorer.exe", 1, 0.3, 190),
        ],
        top_memory: vec![
            process("chrome.exe", 31, 6.1, 3950),
            process("Code.exe", 14, 9.4, 1830),
            process("Memory Compression", 1, 0.0, 1210),
            process("Discord.exe", 6, 1.2, 610),
            process("steam.exe", 1, 0.1, 420),
        ],
        process_count: 241,
        own_memory: 14 << 20,
        uptime_secs: 5 * 86_400 + 7200,
    }
}

fn deep(now: Unix) -> Deep {
    let attribute = |id: u8, current, threshold, raw, pre_fail| AtaAttribute {
        id,
        name: crate::smart::attribute(id).map_or("Vendor specific", |a| a.name).into(),
        current,
        worst: current,
        threshold,
        raw,
        pre_fail,
    };
    let crash = |days: i64, hour: i64, kind, subject: &str, detail: &str, stop_code: Option<u32>| CrashEvent {
        at: now - days * DAY - hour * 3600,
        kind,
        subject: stop_code.map_or(subject.into(), crate::stopcodes::title),
        detail: stop_code.and_then(crate::stopcodes::lookup).map_or(detail, |c| c.meaning).into(),
        source: "System / disk / 153".into(),
        stop_code,
    };
    let repeated = "A read or write had to be repeated.";
    let lost = "The PC stopped without shutting down and without a blue screen. Windows had no time to record why.";
    Deep {
        hardware: Probe::Ok(Hardware {
            computer_name: "DEMO-PC".into(),
            cpu_name: "AMD Ryzen 5 7600 6-Core Processor".into(),
            cores: 6,
            threads: 12,
            base_clock_mhz: 3801,
            board_maker: "ASUSTeK COMPUTER INC.".into(),
            board_model: "TUF GAMING B650-PLUS".into(),
            bios_maker: "American Megatrends Inc.".into(),
            bios_version: "1654".into(),
            bios_date: "08/03/2023".into(),
            memory_slots: 4,
            memory: ["DIMM_A2", "DIMM_B2"]
                .map(|slot| MemoryStick {
                    slot: slot.into(),
                    size: 16 * GIB,
                    kind: "DDR5".into(),
                    rated_mts: Some(6000),
                    running_mts: Some(4800),
                    maker: "Kingston".into(),
                    part: "KF560C36-16".into(),
                })
                .to_vec(),
            ..Default::default()
        }),
        windows: Probe::Ok(WindowsInfo {
            name: "Windows 11 Pro".into(),
            release: "25H2".into(),
            build: 26200,
            revision: 7462,
            edition_id: "Professional".into(),
            installed_at: Some(now - 400 * DAY),
            fast_startup: Some(true),
        }),
        drives: Probe::Ok(vec![
            Drive {
                index: 0,
                model: "WD_BLACK SN770 1TB".into(),
                serial: "DEMO1".into(),
                firmware: "731100WD".into(),
                size: 1_000_204_886_016,
                bus: "NVMe".into(),
                is_ssd: Some(true),
                mounts: vec!["C:".into()],
                windows_status: Some("Healthy".into()),
                temperature_c: Some(44.0),
                smart: Probe::Ok(Smart::Nvme(NvmeHealth {
                    temperature_c: Some(44.0),
                    available_spare: 100,
                    spare_threshold: 10,
                    percentage_used: 6,
                    data_read_bytes: 41_200_000_000_000,
                    data_written_bytes: 28_700_000_000_000,
                    power_cycles: 1204,
                    power_on_hours: 6310,
                    unsafe_shutdowns: 87,
                    ..Default::default()
                })),
            },
            Drive {
                index: 1,
                model: "ST2000DM008-2FR102".into(),
                serial: "DEMO2".into(),
                firmware: "0001".into(),
                size: 2_000_398_934_016,
                bus: "SATA".into(),
                is_ssd: Some(false),
                mounts: vec!["D:".into()],
                windows_status: Some("Healthy".into()),
                temperature_c: Some(39.0),
                smart: Probe::Ok(Smart::Ata(AtaHealth {
                    attributes: vec![
                        attribute(5, 98, 10, 1336, true),
                        attribute(9, 71, 0, 25_610, false),
                        attribute(12, 98, 0, 2377, false),
                        attribute(187, 82, 0, 18, false),
                        attribute(194, 39, 0, 39, false),
                        attribute(197, 100, 0, 16, false),
                        attribute(198, 100, 0, 16, false),
                        attribute(199, 200, 0, 0, false),
                    ],
                })),
            },
        ]),
        crashes: Probe::Ok(CrashLog {
            days: 30,
            events: vec![
                crash(0, 5, CrashKind::PowerLoss, "This PC", lost, None),
                crash(0, 6, CrashKind::DiskError, "Drive 1", repeated, None),
                crash(1, 2, CrashKind::BlueScreen, "", "", Some(0x7A)),
                crash(1, 3, CrashKind::DiskError, "Drive 1", "The drive has a bad block.", None),
                crash(1, 4, CrashKind::DiskError, "Drive 1", repeated, None),
                crash(4, 1, CrashKind::DiskError, "Drive 1", repeated, None),
                crash(9, 8, CrashKind::AppCrash, "game.exe", "Failed in ntdll.dll.", None),
                crash(
                    17,
                    3,
                    CrashKind::GpuReset,
                    "nvlddmkm",
                    "The NVIDIA driver reported that the graphics card stopped responding.",
                    None,
                ),
                crash(26, 9, CrashKind::BlueScreen, "", "", Some(0x139)),
            ],
            gaps: vec![],
        }),
        memory_test: Probe::Ok(Some(MemoryTest {
            at: now - 20 * DAY,
            passed: Some(true),
            message: "The test found no memory errors.".into(),
        })),
        network: Probe::Ok(Network {
            adapters: vec![
                Adapter {
                    name: "Ethernet".into(),
                    description: "Realtek Gaming 2.5GbE Family Controller".into(),
                    up: true,
                    kind: "Wired".into(),
                    link_bps: 1_000_000_000,
                },
                Adapter {
                    name: "Wi-Fi".into(),
                    description: "MediaTek Wi-Fi 6E MT7922".into(),
                    up: false,
                    kind: "Wi-Fi".into(),
                    link_bps: 0,
                },
            ],
            gateways: vec!["192.168.0.1".into()],
            dns_servers: vec!["192.168.0.1".into()],
            internet_works: Some(true),
            ..Default::default()
        }),
        security: Security {
            antivirus: Probe::Ok(vec![AntivirusProduct { name: "Windows Defender".into(), active: true, up_to_date: true }]),
            defender: Probe::Ok(Defender {
                antivirus_on: Some(true),
                real_time_on: Some(true),
                signature_age_days: Some(0),
                mode: "Normal".into(),
            }),
            firewall: Probe::Ok(
                [("Work", false), ("Private", true), ("Public", false)]
                    .map(|(name, in_use)| FirewallProfile { name: name.into(), on: true, in_use })
                    .to_vec(),
            ),
            encryption: Probe::Ok(["C:", "D:"].map(|mount| EncryptedVolume { mount: mount.into(), state: Encryption::Off }).to_vec()),
            secure_boot: Probe::Ok(SecureBoot { on: true, certificates_2023: CertUpdate::InProgress, update_error: None }),
        },
        startup: Startup {
            items: Probe::Ok(
                [
                    ("Discord", "Discord Inc.", true, false),
                    ("OldPrinterHelper", "", true, true),
                    ("Steam", "Valve Corporation", true, false),
                    ("OneDrive", "Microsoft Corporation", false, false),
                ]
                .map(|(name, publisher, enabled, file_missing)| StartupItem {
                    name: name.into(),
                    command: format!(r#""C:\Program Files\{name}\{name}.exe" --minimized"#),
                    path: Some(format!(r"C:\Program Files\{name}\{name}.exe")),
                    location: "Registry, this user".into(),
                    enabled,
                    publisher: publisher.into(),
                    file_missing,
                })
                .to_vec(),
            ),
            services: Probe::Ok(vec![]),
            boot: Probe::NeedsAdmin("boot times".into()),
        },
        updates: Updates {
            services: Probe::Ok(
                ["Windows Update", "Background Intelligent Transfer Service", "Update Orchestrator Service"]
                    .map(|name| UpdateService { name: name.into(), running: name.starts_with('U'), disabled: false })
                    .to_vec(),
            ),
            restart_pending: Probe::Ok(false),
            history: Probe::Ok(vec![
                InstalledUpdate {
                    at: now - 21 * DAY,
                    title: "2026-12 Security Update (KB5078883) (26200.7462)".into(),
                    succeeded: true,
                    error: None,
                },
                InstalledUpdate {
                    at: now - 49 * DAY,
                    title: "2026-11 Security Update (KB5074109) (26200.7171)".into(),
                    succeeded: true,
                    error: None,
                },
            ]),
        },
        devices: Probe::Ok(vec![]),
        displays: Probe::Ok(vec![Display { name: "LG ULTRAGEAR".into(), width: 2560, height: 1440, refresh_hz: 60, max_refresh_hz: 165 }]),
        battery: Probe::Ok(None),
    }
}

pub fn minutes(now: Unix) -> Vec<Minute> {
    (0..3 * 24 * 60)
        .rev()
        // The PC was off for part of each night.
        .filter(|ago| !(300..700).contains(&(ago % 1440)))
        .map(|ago| {
            let live = live(now, 7 * ago as u32);
            let busy = (1500..1620).contains(&ago);
            Minute {
                at: now - ago * 60,
                cpu: if busy { 88.0 } else { live.cpu.total * 0.6 },
                memory: live.memory.used_percent() + if busy { 21.0 } else { 0.0 },
                gpu: live.gpus[0].load,
                gpu_temperature: live.gpus[0].temperature_c,
                down: live.net.down,
                up: live.net.up,
                busiest: if busy { "game.exe" } else { "chrome.exe" }.into(),
            }
        })
        .collect()
}

pub fn changes(now: Unix) -> Vec<Change> {
    [
        (1, "Startup app added: OldPrinterHelper"),
        (5, "Driver changed: NVIDIA GeForce RTX 3060 Ti, from 32.0.15.7688 to 32.0.15.8157"),
        (21, "Windows went from 25H2 26200.7171 to 25H2 26200.7462"),
    ]
    .map(|(days, what)| Change { at: now - days * DAY, after: now - (days + 1) * DAY, what: what.into() })
    .to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{self, Severity};
    use crate::settings::Settings;

    #[test]
    fn the_demo_pc_has_the_problems_it_was_given() {
        let now = 1_798_700_000;
        let d = rules::diagnose(&snapshot(now), &Settings::default(), &[], now);
        assert!(
            d.findings
                .iter()
                .any(|f| f.severity == Severity::Critical && f.title.contains("crash") || f.title.contains("without shutting down"))
        );
        assert!(d.findings.iter().any(|f| f.title == "ST2000DM008-2FR102 (D:) is showing signs of failure"), "{:#?}", d.findings);
        assert_eq!(d.unread.len(), 1);
    }
}
