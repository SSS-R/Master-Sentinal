//! Blue-screen codes in plain words.
//!
//! Wording follows Microsoft's bug check reference. A stop code narrows the
//! search; it rarely proves a cause, and the text must not claim that it does.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Suspect {
    Memory,
    Storage,
    Graphics,
    Hardware,
    Driver,
    Windows,
}

impl Suspect {
    pub fn next_step(self) -> &'static str {
        match self {
            Suspect::Memory => "Turn off any memory overclock (XMP or EXPO) in the BIOS, then run the memory test on the Repair page.",
            Suspect::Storage => "Back up your files first. Then look at the Drives page, and reseat or swap the drive's cable.",
            Suspect::Graphics => {
                "Reinstall the graphics driver from the maker's site, undo any GPU overclock, and watch the GPU temperature under load."
            }
            Suspect::Hardware => {
                "Undo any CPU, GPU or memory overclock or undervolt, update the BIOS, and check cooling and the power supply."
            }
            Suspect::Driver => {
                "Think about which driver or device you added last. The What changed list on the History page helps. Update it or roll it back."
            }
            Suspect::Windows => "Run the Windows file check on the Repair page.",
        }
    }
}

pub struct StopCode {
    pub code: u32,
    pub name: &'static str,
    pub meaning: &'static str,
    pub suspect: Suspect,
}

macro_rules! codes {
    ($($code:literal $name:ident $suspect:ident $meaning:literal;)*) => {
        &[$(StopCode { code: $code, name: stringify!($name), meaning: $meaning, suspect: Suspect::$suspect }),*]
    };
}

const CODES: &[StopCode] = codes! {
    0x0A IRQL_NOT_LESS_OR_EQUAL Driver "A driver touched memory it should not have. Faulty RAM can cause it too.";
    0x19 BAD_POOL_HEADER Driver "A driver damaged Windows' own memory. Faulty RAM can cause it too.";
    0x1A MEMORY_MANAGEMENT Memory "Windows' memory bookkeeping was damaged. Faulty or overclocked RAM is a common cause.";
    0x1E KMODE_EXCEPTION_NOT_HANDLED Driver "A driver did something illegal and nothing caught it.";
    0x24 NTFS_FILE_SYSTEM Storage "Windows failed while reading or writing the file system.";
    0x3B SYSTEM_SERVICE_EXCEPTION Driver "Windows crashed while running a request from an app, often inside a driver.";
    0x4E PFN_LIST_CORRUPT Memory "The list of memory pages was damaged. Faulty RAM or a bad driver can do this.";
    0x50 PAGE_FAULT_IN_NONPAGED_AREA Memory "Windows asked for memory that was not there. Faulty RAM, a bad driver or a damaged disk can cause it.";
    0x77 KERNEL_STACK_INPAGE_ERROR Storage "Windows could not read its own data back from the drive.";
    0x7A KERNEL_DATA_INPAGE_ERROR Storage "Windows could not read its own data back from the drive. Suspect the drive, its cable or RAM.";
    0x7B INACCESSIBLE_BOOT_DEVICE Storage "Windows lost access to the drive it starts from.";
    0x7E SYSTEM_THREAD_EXCEPTION_NOT_HANDLED Driver "A driver crashed inside Windows.";
    0x7F UNEXPECTED_KERNEL_MODE_TRAP Hardware "The processor hit an error it could not handle. Often hardware or an unstable overclock.";
    0x9C MACHINE_CHECK_EXCEPTION Hardware "The processor reported a hardware failure.";
    0x9F DRIVER_POWER_STATE_FAILURE Driver "A device did not wake up or go to sleep in time.";
    0xA0 INTERNAL_POWER_ERROR Driver "Windows failed while changing power state.";
    0xBE ATTEMPTED_WRITE_TO_READONLY_MEMORY Driver "A driver tried to write to protected memory.";
    0xC2 BAD_POOL_CALLER Driver "A driver used Windows' memory wrongly.";
    0xC4 DRIVER_VERIFIER_DETECTED_VIOLATION Driver "Driver Verifier is switched on and caught a faulty driver.";
    0xC5 DRIVER_CORRUPTED_EXPOOL Driver "A driver damaged Windows' memory.";
    0xD1 DRIVER_IRQL_NOT_LESS_OR_EQUAL Driver "A driver touched memory at the wrong moment. Network drivers are frequent offenders.";
    0xE2 MANUALLY_INITIATED_CRASH Windows "Someone triggered this crash on purpose with the keyboard.";
    0xEF CRITICAL_PROCESS_DIED Windows "A program that Windows cannot live without stopped. Damaged system files or a failing drive can cause it.";
    0xF4 CRITICAL_OBJECT_TERMINATION Storage "A program that Windows cannot live without stopped, often because the drive disappeared.";
    0xF7 DRIVER_OVERRAN_STACK_BUFFER Driver "A driver wrote past the end of its own memory.";
    0xFC ATTEMPTED_EXECUTE_OF_NOEXECUTE_MEMORY Driver "A driver tried to run data as code.";
    0x101 CLOCK_WATCHDOG_TIMEOUT Hardware "A processor core stopped answering. Typical of an unstable overclock or too little voltage.";
    0x109 CRITICAL_STRUCTURE_CORRUPTION Driver "Windows found its own code altered in memory, by a driver or by faulty RAM.";
    0x10E VIDEO_MEMORY_MANAGEMENT_INTERNAL Graphics "The graphics driver mismanaged video memory.";
    0x113 VIDEO_DXGKRNL_FATAL_ERROR Graphics "Windows' graphics system hit a fatal error.";
    0x116 VIDEO_TDR_FAILURE Graphics "The graphics card stopped responding and could not be restarted.";
    0x117 VIDEO_TDR_TIMEOUT_DETECTED Graphics "The graphics card took too long to respond.";
    0x119 VIDEO_SCHEDULER_INTERNAL_ERROR Graphics "The graphics scheduler found a fatal problem.";
    0x124 WHEA_UNCORRECTABLE_ERROR Hardware "The hardware itself reported a fatal error. Unstable overclocks, heat and power are the usual causes.";
    0x12B FAULTY_HARDWARE_CORRUPTED_PAGE Memory "Windows found a flipped bit in memory. This points at RAM.";
    0x133 DPC_WATCHDOG_VIOLATION Driver "A driver held the system up for too long. Storage and network drivers are common causes.";
    0x139 KERNEL_SECURITY_CHECK_FAILURE Driver "Windows found damaged internal data, from a driver or faulty RAM.";
    0x13A KERNEL_MODE_HEAP_CORRUPTION Driver "A driver damaged Windows' memory.";
    0x144 BUGCODE_USB3_DRIVER Driver "The USB driver or a USB device failed.";
    0x154 UNEXPECTED_STORE_EXCEPTION Storage "Compressed memory or the page file failed. Check the system drive first.";
    0x1000007E SYSTEM_THREAD_EXCEPTION_NOT_HANDLED_M Driver "A driver crashed inside Windows.";
    0xC000021A WINLOGON_FATAL_ERROR Windows "The sign-in process died. Damaged system files are the usual cause.";
};

pub fn lookup(code: u32) -> Option<&'static StopCode> {
    CODES.iter().find(|c| c.code == code)
}

/// `0x9F DRIVER_POWER_STATE_FAILURE`
pub fn title(code: u32) -> String {
    match lookup(code) {
        Some(known) => format!("0x{code:X} {}", known.name),
        None => format!("0x{code:X}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique_and_found() {
        let mut seen: Vec<_> = CODES.iter().map(|c| c.code).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), CODES.len());
        assert_eq!(title(0x124), "0x124 WHEA_UNCORRECTABLE_ERROR");
        assert_eq!(title(0xDEAD), "0xDEAD");
    }
}
