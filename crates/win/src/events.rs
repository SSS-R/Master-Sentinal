//! Asks the Windows event logs for the few events that mean trouble.

use crate::common::*;
use sentinal_core::events::{self, RawEvent};
use sentinal_core::model::{Boot, CrashLog, MemoryTest};
use sentinal_core::probe::Probe;
use windows::Win32::Foundation::ERROR_NO_MORE_ITEMS;
use windows::Win32::System::EventLog::*;
use windows::core::{PCWSTR, Result};

const DAYS: u32 = 30;
/// A failing drive can log thousands of errors. The newest are enough.
const MOST_EVENTS: usize = 500;

/// (channel, provider, event ids)
const TROUBLE: [(&str, &str, &[u32]); 13] = [
    ("System", "Microsoft-Windows-WER-SystemErrorReporting", &[1001]),
    ("System", "Microsoft-Windows-Kernel-Power", &[41]),
    ("System", "Microsoft-Windows-WHEA-Logger", &[]),
    ("System", "Display", &[4101]),
    ("System", "nvlddmkm", &[153]),
    ("System", "disk", &[7, 11, 51, 52, 153, 154]),
    ("System", "storahci", &[11, 129]),
    ("System", "stornvme", &[11, 129]),
    ("System", "Ntfs", &[55]),
    ("System", "Microsoft-Windows-Ntfs", &[55]),
    ("Application", "Application Error", &[1000]),
    ("Application", "Application Hang", &[1002]),
    ("Application", "Windows Error Reporting", &[1001]),
];

pub fn crashes() -> (Probe<CrashLog>, Probe<Option<MemoryTest>>) {
    let mut raw = Vec::new();
    let mut gaps = Vec::new();
    for (channel, provider, ids) in TROUBLE {
        // Only problem levels, except for sources that report trouble as information.
        let levels = if matches!(provider, "Windows Error Reporting") { "" } else { " and (Level=1 or Level=2 or Level=3)" };
        let mut filter = format!("Provider[@Name='{provider}']{levels}");
        if !ids.is_empty() {
            let ids: Vec<_> = ids.iter().map(|id| format!("EventID={id}")).collect();
            filter.push_str(&format!(" and ({})", ids.join(" or ")));
        }
        match query(channel, &filter, Some(DAYS), MOST_EVENTS) {
            Ok(events) => raw.extend(events),
            Err(error) => gaps.push(format!("{provider}: {}", describe(&error))),
        }
    }
    let log = if gaps.len() == TROUBLE.len() {
        Probe::Failed(gaps.swap_remove(0))
    } else {
        Probe::Ok(CrashLog { days: DAYS, events: events::crash_history(&raw), gaps })
    };
    let test = match query("System", "Provider[@Name='Microsoft-Windows-MemoryDiagnostics-Results']", None, 1) {
        Ok(events) => Probe::Ok(events.first().map(events::memory_test)),
        Err(error) => failed(error, "the memory test result"),
    };
    (log, test)
}

pub fn boot() -> Probe<Boot> {
    let channel = "Microsoft-Windows-Diagnostics-Performance/Operational";
    match query(channel, "(EventID >= 100 and EventID <= 110)", Some(DAYS), 100) {
        Ok(events) => match events::boot_report(&events) {
            Some(boot) => Probe::Ok(boot),
            None => Probe::Unsupported(format!("Windows measured no start in the last {DAYS} days")),
        },
        Err(error) if error.code() == windows::Win32::Foundation::ERROR_EVT_CHANNEL_NOT_FOUND.to_hresult() => {
            Probe::Unsupported("this Windows edition does not measure it".into())
        }
        Err(error) => failed(error, "boot times"),
    }
}

struct EventHandle(EVT_HANDLE);

impl Drop for EventHandle {
    fn drop(&mut self) {
        // SAFETY: owned and closed once.
        let _ = unsafe { EvtClose(self.0) };
    }
}

/// Newest first. `filter` is an XPath condition written in this file.
fn query(channel: &str, filter: &str, days: Option<u32>, most: usize) -> Result<Vec<RawEvent>> {
    let since = days.map(|d| format!(" and TimeCreated[timediff(@SystemTime) <= {}]", d as u64 * 86_400_000)).unwrap_or_default();
    let (channel, xpath) = (wide(channel), wide(&format!("*[System[{filter}{since}]]")));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    let results = EventHandle(unsafe {
        EvtQuery(None, PCWSTR(channel.as_ptr()), PCWSTR(xpath.as_ptr()), EvtQueryChannelPath.0 | EvtQueryReverseDirection.0)?
    });
    let mut events = Vec::new();
    while events.len() < most {
        let mut batch = [0isize; 16];
        let mut count = 0;
        // SAFETY: the slice carries its length.
        match unsafe { EvtNext(results.0, &mut batch, 10_000, 0, &mut count) } {
            Err(error) if error.code() == ERROR_NO_MORE_ITEMS.to_hresult() => break,
            other => other?,
        }
        // Every handle is owned before any of them is read.
        let batch: Vec<_> = batch[..count as usize].iter().map(|h| EventHandle(EVT_HANDLE(*h))).collect();
        events.extend(batch.iter().filter_map(render).filter_map(|xml| events::parse_xml(&xml)));
    }
    events.truncate(most);
    Ok(events)
}

fn render(event: &EventHandle) -> Option<String> {
    let mut buffer = vec![0u16; 4096];
    loop {
        let (mut used, mut properties) = (0, 0);
        let size = size_of_val(&buffer[..]) as u32;
        // SAFETY: the buffer is valid for `size` bytes.
        let done =
            unsafe { EvtRender(None, event.0, EvtRenderEventXml.0, size, Some(buffer.as_mut_ptr().cast()), &mut used, &mut properties) };
        match done {
            Ok(()) => return Some(from_wide(&buffer)),
            Err(_) if used > size => buffer = vec![0; used as usize / 2 + 1],
            Err(_) => return None,
        }
    }
}
