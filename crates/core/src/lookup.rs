//! Small tables: Windows support dates, Device Manager codes and error codes.

use crate::model::{Unix, WindowsInfo};
use chrono::NaiveDate;

struct Release {
    build: u32,
    name: &'static str,
    consumer: (i32, u32, u32),
    enterprise: (i32, u32, u32),
}

/// Last day of security updates, from Microsoft's Windows lifecycle pages,
/// checked in December 2026.
const RELEASES: &[Release] = &[
    Release { build: 19045, name: "Windows 10 22H2", consumer: (2025, 10, 14), enterprise: (2025, 10, 14) },
    Release { build: 22000, name: "Windows 11 21H2", consumer: (2023, 10, 10), enterprise: (2024, 10, 8) },
    Release { build: 22621, name: "Windows 11 22H2", consumer: (2024, 10, 8), enterprise: (2025, 10, 14) },
    Release { build: 22631, name: "Windows 11 23H2", consumer: (2025, 11, 11), enterprise: (2026, 11, 10) },
    Release { build: 26100, name: "Windows 11 24H2", consumer: (2026, 10, 13), enterprise: (2027, 10, 12) },
    Release { build: 26200, name: "Windows 11 25H2", consumer: (2027, 10, 12), enterprise: (2028, 10, 10) },
    Release { build: 26300, name: "Windows 11 26H2", consumer: (2028, 10, 10), enterprise: (2029, 10, 9) },
    Release { build: 28000, name: "Windows 11 26H1", consumer: (2028, 3, 14), enterprise: (2029, 3, 13) },
];

/// When this Windows stops (or stopped) getting security updates. `None` when
/// the table does not know the build, or the edition follows other rules.
pub fn support_ends(windows: &WindowsInfo) -> Option<NaiveDate> {
    let edition = windows.edition_id.to_ascii_lowercase();
    // LTSC and Server share build numbers with ordinary releases.
    if edition.contains("server") || edition.contains("iot") || edition.starts_with("enterprises") {
        return None;
    }
    let release = RELEASES.iter().find(|r| r.build == windows.build)?;
    let long = edition.starts_with("enterprise") || edition.starts_with("education");
    let (y, m, d) = if long { release.enterprise } else { release.consumer };
    NaiveDate::from_ymd_opt(y, m, d)
}

pub fn release_name(build: u32) -> Option<&'static str> {
    RELEASES.iter().find(|r| r.build == build).map(|r| r.name)
}

/// Windows 10 PCs that joined Extended Security Updates are covered until then.
pub const WINDOWS_10_ESU_ENDS: (i32, u32, u32) = (2027, 10, 12);

pub fn day(at: Unix) -> NaiveDate {
    chrono::DateTime::from_timestamp(at, 0).unwrap_or_default().date_naive()
}

/// Reasons for the codes Device Manager shows, after Microsoft's list.
pub fn device_problem(code: u32) -> &'static str {
    match code {
        1 => "It is not set up correctly.",
        3 => "Its driver may be damaged, or the PC is low on memory.",
        10 => "It could not start.",
        12 => "It could not get the resources it needs.",
        14 => "It needs a restart before it can work.",
        18 | 28 => "Its driver is missing or needs to be reinstalled.",
        19 => "Its settings in the registry are damaged.",
        22 => "It is switched off in Device Manager.",
        24 => "It is not present or not working.",
        29 => "The BIOS did not give it what it needs.",
        31 | 32 => "Windows could not load its driver.",
        37 | 39 => "Its driver failed to load and may be damaged.",
        38 => "An old copy of its driver is still in memory. Restart the PC.",
        43 => "It reported a problem and Windows stopped it.",
        45 => "It is not connected.",
        47 => "It was prepared for removal. Unplug it and plug it back in.",
        48 => "Its driver is blocked because it is known to cause problems.",
        52 => "Its driver has no valid signature.",
        _ => "Windows reports a problem with it.",
    }
}

/// Reasons for error codes that Windows Update and the repair tools return.
pub fn error_reason(code: u32) -> Option<&'static str> {
    Some(match code {
        5 | 0x8007_0005 => "Access was denied. Another program may be holding the file or drive.",
        87 | 0x8007_0057 => "Windows rejected the request as invalid.",
        3017 | 0x8007_0BC9 | 0x8007_0BC2 => "An earlier update or repair is waiting for a restart.",
        0x8007_0002 => "A file that Windows needs is missing.",
        0x8007_0070 => "There is not enough free space on the drive.",
        0x8007_0643 => "The installer failed. For update KB5034441 this means that the recovery partition is too small.",
        0x800F_081F => "Windows could not find the files it needs to repair itself.",
        0x800F_0906 | 0x800F_0907 => "Windows could not download the files it needs to repair itself.",
        0x800F_0922 => "The update could not finish. A small system partition or a VPN can cause this.",
        0x8024_0034 => "The update failed to download.",
        0x8024_200B => "The update's installer failed.",
        0x8024_402C | 0x8007_2EE7 | 0x8007_2EFE | 0x8007_2EFD => "Windows could not reach the update servers.",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windows(build: u32, edition: &str) -> WindowsInfo {
        WindowsInfo { build, edition_id: edition.into(), ..Default::default() }
    }

    #[test]
    fn support_dates_depend_on_the_edition() {
        let date = |y, m, d| NaiveDate::from_ymd_opt(y, m, d);
        assert_eq!(support_ends(&windows(26100, "Professional")), date(2026, 10, 13));
        assert_eq!(support_ends(&windows(26100, "Enterprise")), date(2027, 10, 12));
        assert_eq!(support_ends(&windows(26100, "EnterpriseS")), None);
        assert_eq!(support_ends(&windows(26100, "ServerDatacenter")), None);
        assert_eq!(support_ends(&windows(99999, "Core")), None);
    }

    #[test]
    fn every_date_in_the_table_is_real() {
        for release in RELEASES {
            for (y, m, d) in [release.consumer, release.enterprise] {
                assert!(NaiveDate::from_ymd_opt(y, m, d).is_some(), "{}", release.name);
            }
        }
    }
}
