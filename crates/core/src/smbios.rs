//! Reads board, BIOS, chassis and memory details out of the SMBIOS tables.
//!
//! The firmware publishes these tables to any user, so this needs neither WMI
//! nor administrator rights.

use crate::model::{Hardware, MemoryStick};

struct Structure<'a> {
    kind: u8,
    data: &'a [u8],
    strings: Vec<String>,
}

impl Structure<'_> {
    fn byte(&self, at: usize) -> u8 {
        self.data.get(at).copied().unwrap_or(0)
    }
    fn word(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.byte(at), self.byte(at + 1)])
    }
    fn dword(&self, at: usize) -> u32 {
        (self.word(at) as u32) | ((self.word(at + 2) as u32) << 16)
    }
    /// Strings are numbered from 1; board makers leave placeholders in them.
    fn string(&self, at: usize) -> String {
        const PLACEHOLDERS: [&str; 7] = [
            "to be filled by o.e.m.",
            "default string",
            "system manufacturer",
            "system product name",
            "not specified",
            "unknown",
            "o.e.m.",
        ];
        let text = match self.byte(at) {
            0 => return String::new(),
            n => self.strings.get(n as usize - 1).map(|s| s.trim()).unwrap_or(""),
        };
        if PLACEHOLDERS.contains(&text.to_ascii_lowercase().as_str()) { String::new() } else { text.to_owned() }
    }
}

fn structures(mut table: &[u8]) -> Vec<Structure<'_>> {
    let mut found = Vec::new();
    while table.len() >= 4 {
        let length = table[1] as usize;
        if length < 4 || table.len() < length {
            break;
        }
        let (kind, data) = (table[0], &table[..length]);
        // Strings follow, each ending in NUL, with an extra NUL after the last.
        let tail = &table[length..];
        let Some(end) = tail.windows(2).position(|pair| pair == [0, 0]) else { break };
        let strings = tail[..end].split(|b| *b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
        found.push(Structure { kind, data, strings });
        if kind == 127 {
            break;
        }
        table = &tail[end + 2..];
    }
    found
}

const LAPTOP_CHASSIS: [u8; 9] = [8, 9, 10, 11, 12, 14, 30, 31, 32];

/// `table` is the raw structure table, without Windows' `RawSMBIOSData` header.
pub fn parse(table: &[u8]) -> Hardware {
    let mut hw = Hardware::default();
    for s in structures(table) {
        match s.kind {
            0 => {
                hw.bios_maker = s.string(4);
                hw.bios_version = s.string(5);
                hw.bios_date = s.string(8);
            }
            1 => {
                hw.system_maker = s.string(4);
                hw.system_model = s.string(5);
            }
            2 if hw.board_model.is_empty() => {
                hw.board_maker = s.string(4);
                hw.board_model = s.string(5);
                hw.board_serial = s.string(7);
            }
            // The top bit of the chassis type is a lock flag.
            3 => hw.is_laptop |= LAPTOP_CHASSIS.contains(&(s.byte(5) & 0x7f)),
            17 => {
                hw.memory_slots += 1;
                hw.memory.extend(memory_stick(&s));
            }
            _ => {}
        }
    }
    hw
}

fn memory_stick(s: &Structure) -> Option<MemoryStick> {
    let size = match s.word(0x0c) {
        0 | 0xffff => return None,
        0x7fff => (s.dword(0x1c) & 0x7fff_ffff) as u64 * 1024 * 1024,
        n if n & 0x8000 != 0 => (n & 0x7fff) as u64 * 1024,
        n => n as u64 * 1024 * 1024,
    };
    let speed = |word_at: usize, extended_at: usize| match s.word(word_at) {
        0 => None,
        0xffff => Some(s.dword(extended_at)).filter(|v| *v > 0),
        n => Some(n as u32),
    };
    let kind = match s.byte(0x12) {
        0x18 => "DDR3",
        0x1a => "DDR4",
        0x1e => "LPDDR4",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        _ => "RAM",
    };
    Some(MemoryStick {
        slot: s.string(0x10),
        size,
        kind: kind.into(),
        rated_mts: speed(0x15, 0x54),
        running_mts: speed(0x20, 0x58),
        maker: s.string(0x17),
        part: s.string(0x1a),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn structure(kind: u8, mut body: Vec<u8>, strings: &[&str]) -> Vec<u8> {
        let mut out = vec![kind, body.len() as u8 + 4, 0, 0];
        out.append(&mut body);
        for s in strings {
            out.extend(s.as_bytes());
            out.push(0);
        }
        if strings.is_empty() {
            out.push(0);
        }
        out.push(0);
        out
    }

    fn stick(size_mb: u16, rated: u16, running: u16) -> Vec<u8> {
        let mut body = vec![0u8; 0x5c - 4];
        let mut put = |at: usize, bytes: &[u8]| body[at - 4..at - 4 + bytes.len()].copy_from_slice(bytes);
        put(0x0c, &size_mb.to_le_bytes());
        put(0x10, &[1]);
        put(0x12, &[0x22]);
        put(0x15, &rated.to_le_bytes());
        put(0x17, &[2]);
        put(0x1a, &[3]);
        put(0x20, &running.to_le_bytes());
        structure(17, body, &["DIMM_A2", "Kingston", "KF560C36-16  "])
    }

    #[test]
    fn reads_a_desktop() {
        let mut table = structure(2, vec![1, 2, 0, 3], &["ASUS", "TUF B650", "SN-1"]);
        table.extend(structure(3, vec![0, 0x83, 0, 0, 0], &[]));
        table.extend(stick(16_384, 6000, 4800));
        table.extend(stick(0, 0, 0));
        table.extend(structure(127, vec![], &[]));
        let hw = parse(&table);
        assert_eq!((hw.board_maker.as_str(), hw.board_model.as_str(), hw.board_serial.as_str()), ("ASUS", "TUF B650", "SN-1"));
        assert!(!hw.is_laptop);
        assert_eq!((hw.memory_slots, hw.memory.len()), (2, 1));
        let module = &hw.memory[0];
        assert_eq!((module.size, module.kind.as_str()), (16 << 30, "DDR5"));
        assert_eq!((module.rated_mts, module.running_mts), (Some(6000), Some(4800)));
        assert_eq!((module.slot.as_str(), module.part.as_str()), ("DIMM_A2", "KF560C36-16"));
    }

    #[test]
    fn placeholders_and_laptops() {
        let mut table = structure(1, vec![1, 2, 0, 0], &["To Be Filled By O.E.M.", "ThinkPad"]);
        table.extend(structure(3, vec![0, 10, 0, 0, 0], &[]));
        let hw = parse(&table);
        assert_eq!((hw.system_maker.as_str(), hw.system_model.as_str()), ("", "ThinkPad"));
        assert!(hw.is_laptop);
    }

    #[test]
    fn a_truncated_table_does_not_panic() {
        let table = stick(16_384, 6000, 4800);
        for cut in 0..table.len() {
            parse(&table[..cut]);
        }
    }
}
