//! Decoding the health data that drives keep about themselves.
//!
//! The bytes come from the drive, so nothing here may trust their length or
//! content.

use crate::model::{AtaAttribute, AtaHealth, NvmeHealth};

const NVME_LOG_LEN: usize = 512;
const ATA_PAGE_LEN: usize = 512;

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

/// NVMe counters are 128 bits wide. No real drive needs more than 64.
fn u128_at(data: &[u8], at: usize) -> u64 {
    let mut raw = [0u8; 16];
    raw.copy_from_slice(&data[at..at + 16]);
    u64::try_from(u128::from_le_bytes(raw)).unwrap_or(u64::MAX)
}

/// NVMe Base Specification, "SMART / Health Information" (log page 02h).
pub fn parse_nvme(log: &[u8]) -> Result<NvmeHealth, String> {
    if log.len() < NVME_LOG_LEN {
        return Err(format!("the drive returned {} bytes instead of {NVME_LOG_LEN}", log.len()));
    }
    if log[..NVME_LOG_LEN].iter().all(|b| *b == 0) {
        return Err("the drive returned an empty health log".into());
    }
    let kelvin = u16_at(log, 1);
    // One "data unit" is 1000 blocks of 512 bytes.
    let units = |at| u128_at(log, at).saturating_mul(512_000);
    Ok(NvmeHealth {
        critical_warning: log[0],
        temperature_c: (kelvin > 0).then_some(kelvin as f32 - 273.0),
        available_spare: log[3],
        spare_threshold: log[4],
        percentage_used: log[5],
        data_read_bytes: units(32),
        data_written_bytes: units(48),
        power_cycles: u128_at(log, 112),
        power_on_hours: u128_at(log, 128),
        unsafe_shutdowns: u128_at(log, 144),
        media_errors: u128_at(log, 160),
        warning_temp_minutes: u32_at(log, 192),
        critical_temp_minutes: u32_at(log, 196),
    })
}

/// ATA "SMART READ DATA" (and, when the drive has one, the threshold page).
pub fn parse_ata(data: &[u8], thresholds: Option<&[u8]>) -> Result<AtaHealth, String> {
    if data.len() < ATA_PAGE_LEN {
        return Err(format!("the drive returned {} bytes instead of {ATA_PAGE_LEN}", data.len()));
    }
    let sum = data[..ATA_PAGE_LEN].iter().fold(0u8, |sum, b| sum.wrapping_add(*b));
    if sum != 0 {
        return Err("the drive's health data failed its checksum".into());
    }
    let threshold_of = |id: u8| -> u8 {
        let Some(page) = thresholds.filter(|page| page.len() >= ATA_PAGE_LEN) else { return 0 };
        page[2..362].as_chunks::<12>().0.iter().find(|entry| entry[0] == id).map_or(0, |entry| entry[1])
    };
    let attributes: Vec<_> = data[2..362]
        .as_chunks::<12>()
        .0
        .iter()
        .filter(|entry| entry[0] != 0)
        .map(|entry| {
            let mut raw = [0u8; 8];
            raw[..6].copy_from_slice(&entry[5..11]);
            AtaAttribute {
                id: entry[0],
                name: attribute(entry[0]).map_or("Vendor specific", |a| a.name).to_owned(),
                current: entry[3],
                worst: entry[4],
                threshold: threshold_of(entry[0]),
                raw: u64::from_le_bytes(raw),
                pre_fail: u16_at(entry, 1) & 1 == 1,
            }
        })
        .collect();
    if attributes.is_empty() {
        return Err("the drive reports no health attributes".into());
    }
    Ok(AtaHealth { attributes })
}

pub struct AttributeInfo {
    pub id: u8,
    pub name: &'static str,
    pub meaning: &'static str,
}

/// Attributes whose meaning is shared across makers. Anything else is shown as
/// "Vendor specific" rather than guessed at.
const ATTRIBUTES: &[AttributeInfo] = &[
    AttributeInfo { id: 1, name: "Raw read error rate", meaning: "Seagate drives show huge numbers here when healthy." },
    AttributeInfo { id: 3, name: "Spin-up time", meaning: "How long the platters take to reach speed." },
    AttributeInfo { id: 4, name: "Start/stop count", meaning: "Times the platters were started." },
    AttributeInfo { id: 5, name: "Reallocated sectors", meaning: "Bad spots the drive gave up on and replaced with spares." },
    AttributeInfo { id: 7, name: "Seek error rate", meaning: "Seagate drives show huge numbers here when healthy." },
    AttributeInfo { id: 9, name: "Power-on hours", meaning: "Total time switched on." },
    AttributeInfo {
        id: 10,
        name: "Spin retry count",
        meaning: "Failed attempts to start the platters. Points to a worn motor or weak power.",
    },
    AttributeInfo { id: 12, name: "Power cycles", meaning: "Times the drive was switched on." },
    AttributeInfo { id: 187, name: "Reported uncorrectable errors", meaning: "Reads that failed even after error correction." },
    AttributeInfo { id: 188, name: "Command timeouts", meaning: "Commands that never finished. Often a cable or power problem." },
    AttributeInfo { id: 190, name: "Airflow temperature", meaning: "Drive temperature." },
    AttributeInfo { id: 192, name: "Unsafe shutdowns", meaning: "Times power was cut without a proper shutdown." },
    AttributeInfo { id: 193, name: "Load cycles", meaning: "Times the heads were parked." },
    AttributeInfo { id: 194, name: "Temperature", meaning: "Drive temperature." },
    AttributeInfo { id: 196, name: "Reallocation events", meaning: "Attempts to replace a bad spot." },
    AttributeInfo {
        id: 197,
        name: "Pending sectors",
        meaning: "Spots the drive could not read and is waiting to retry. Files there may already be damaged.",
    },
    AttributeInfo { id: 198, name: "Offline uncorrectable", meaning: "Bad spots found by the drive's own background scan." },
    AttributeInfo {
        id: 199,
        name: "Interface CRC errors",
        meaning: "Data garbled between drive and board. Usually the cable, not the drive.",
    },
    AttributeInfo { id: 241, name: "Total written", meaning: "Data written over the drive's life, in the maker's own unit." },
    AttributeInfo { id: 242, name: "Total read", meaning: "Data read over the drive's life, in the maker's own unit." },
];

pub fn attribute(id: u8) -> Option<&'static AttributeInfo> {
    ATTRIBUTES.iter().find(|a| a.id == id)
}

impl AtaHealth {
    pub fn get(&self, id: u8) -> Option<&AtaAttribute> {
        self.attributes.iter().find(|a| a.id == id)
    }

    /// The value without the extra numbers that some makers pack into the upper
    /// bytes, such as minutes beside hours.
    pub fn value(&self, id: u8) -> Option<u64> {
        let mask = match id {
            5 => 0xffff,
            9 => 0xff_ffff,
            190 | 194 => 0xff,
            187 | 197..=199 => 0xffff_ffff,
            _ => u64::MAX,
        };
        self.get(id).map(|a| a.raw & mask)
    }

    /// Counters above zero that mean lost or unreadable data. SSDs retire worn
    /// blocks all their life, and some change the other counters for no reason,
    /// so for them only reads that failed for good count.
    pub fn damage(&self, is_ssd: bool) -> impl Iterator<Item = (u8, u64)> {
        let ids: &[u8] = if is_ssd { &[187] } else { &[5, 187, 197, 198] };
        ids.iter().filter_map(|id| Some((*id, self.value(*id).filter(|count| *count > 0)?)))
    }

    pub fn temperature_c(&self) -> Option<f32> {
        [194, 190].iter().filter_map(|id| self.value(*id)).map(|value| value as f32).find(|c| (1.0..=100.0).contains(c))
    }
}

/// The counters that predict failure, under stable names, so that they can be
/// compared from one day to the next.
pub fn failure_counters(smart: &crate::model::Smart) -> Vec<(&'static str, u64)> {
    match smart {
        crate::model::Smart::Nvme(n) => vec![("media errors", n.media_errors)],
        crate::model::Smart::Ata(a) => [
            (5, "reallocated sectors"),
            (187, "uncorrectable errors"),
            (197, "pending sectors"),
            (198, "offline uncorrectable sectors"),
            (199, "interface CRC errors"),
        ]
        .iter()
        .filter_map(|(id, name)| a.value(*id).map(|value| (*name, value)))
        .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Smart;

    fn nvme_log() -> Vec<u8> {
        let mut log = vec![0u8; 512];
        log[0] = 0b0000_0100;
        log[1..3].copy_from_slice(&314u16.to_le_bytes());
        log[3] = 100;
        log[4] = 10;
        log[5] = 7;
        log[32..48].copy_from_slice(&10u128.to_le_bytes());
        log[48..64].copy_from_slice(&2_000_000u128.to_le_bytes());
        log[128..144].copy_from_slice(&8_760u128.to_le_bytes());
        log[144..160].copy_from_slice(&31u128.to_le_bytes());
        log[160..176].copy_from_slice(&3u128.to_le_bytes());
        log[196..200].copy_from_slice(&12u32.to_le_bytes());
        log
    }

    #[test]
    fn nvme_fields_land_where_the_spec_says() {
        let health = parse_nvme(&nvme_log()).unwrap();
        assert_eq!(health.critical_warning, 4);
        assert_eq!(health.temperature_c, Some(41.0));
        assert_eq!((health.available_spare, health.spare_threshold), (100, 10));
        assert_eq!(health.percentage_used, 7);
        assert_eq!(health.data_read_bytes, 5_120_000);
        assert_eq!(health.data_written_bytes, 1_024_000_000_000);
        assert_eq!(health.power_on_hours, 8_760);
        assert_eq!(health.unsafe_shutdowns, 31);
        assert_eq!(health.media_errors, 3);
        assert_eq!(health.critical_temp_minutes, 12);
    }

    #[test]
    fn short_or_blank_nvme_logs_are_errors_not_zeroes() {
        assert!(parse_nvme(&[0; 100]).is_err());
        assert!(parse_nvme(&[0; 512]).unwrap_err().contains("empty"));
    }

    fn ata_page(rows: &[(u8, u16, u8, u8, u64)]) -> Vec<u8> {
        let mut page = vec![0u8; 512];
        for (i, (id, flags, current, worst, raw)) in rows.iter().enumerate() {
            let at = 2 + i * 12;
            page[at] = *id;
            page[at + 1..at + 3].copy_from_slice(&flags.to_le_bytes());
            page[at + 3] = *current;
            page[at + 4] = *worst;
            page[at + 5..at + 11].copy_from_slice(&raw.to_le_bytes()[..6]);
        }
        let sum = page.iter().fold(0u8, |s, b| s.wrapping_add(*b));
        page[511] = 0u8.wrapping_sub(sum);
        page
    }

    #[test]
    fn ata_attributes_thresholds_and_packed_temperature() {
        let data = ata_page(&[
            (5, 0x33, 98, 98, 16),
            (9, 0x32, 60, 60, 0x0012_0000_7530),
            (187, 0x32, 100, 100, 0x0001_0000_0000),
            (194, 0x22, 35, 40, 0x0030_0014_0023),
        ]);
        let mut limits = vec![0u8; 512];
        limits[2] = 5;
        limits[3] = 36;
        let health = parse_ata(&data, Some(&limits)).unwrap();
        let reallocated = health.get(5).unwrap();
        assert_eq!((reallocated.raw, reallocated.threshold, reallocated.pre_fail), (16, 36, true));
        assert_eq!(health.temperature_c(), Some(35.0));
        assert_eq!(health.value(9), Some(30_000));
        assert_eq!(health.damage(false).collect::<Vec<_>>(), [(5, 16)]);
        assert_eq!(health.damage(true).count(), 0);
        assert_eq!(failure_counters(&Smart::Ata(health)), vec![("reallocated sectors", 16), ("uncorrectable errors", 0)]);
    }

    #[test]
    fn a_corrupt_ata_page_is_rejected() {
        let mut data = ata_page(&[(5, 0x33, 100, 100, 0)]);
        data[20] ^= 0xff;
        assert!(parse_ata(&data, None).unwrap_err().contains("checksum"));
        assert!(parse_ata(&[0; 512], None).unwrap_err().contains("no health attributes"));
    }
}
