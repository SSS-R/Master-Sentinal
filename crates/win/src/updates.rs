//! Windows Update: its services, its history, and a waiting restart.

use crate::common::*;
use crate::startup::{service_manager, services, start_type};
use sentinal_core::model::{InstalledUpdate, UpdateService, Updates};
use sentinal_core::probe::Probe;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Services::SERVICE_DISABLED;
use windows::Win32::System::UpdateAgent::*;
use windows::core::Result;
use windows_registry::LOCAL_MACHINE;

/// Threat lists for Defender arrive daily and would hide a missing Windows update.
const DAILY_UPDATES: [&str; 2] = ["KB2267602", "KB4052623"];
/// Updates of Store apps, which Windows retries by itself until they work.
const STORE_SERVICE: &str = "855E8A7C-ECB4-4CA3-B045-1DFA50104289";
const LATEST: i32 = 200;

pub fn updates() -> Updates {
    Updates {
        services: update_services().map_or_else(|error| failed(error, "the update services"), Probe::Ok),
        restart_pending: Probe::Ok(restart_pending()),
        history: history().map_or_else(|error| failed(error, "the update history"), Probe::Ok),
    }
}

fn update_services() -> Result<Vec<UpdateService>> {
    let manager = service_manager()?;
    let all = services(&manager)?;
    Ok(["wuauserv", "bits", "usosvc"]
        .into_iter()
        .filter_map(|name| {
            let state = all.get(name)?;
            Some(UpdateService {
                name: state.display_name.clone(),
                running: state.running,
                disabled: start_type(&manager, name) == Some(SERVICE_DISABLED),
            })
        })
        .collect())
}

/// Only the two marks that mean an update. A third one, for renamed files, is
/// set by ordinary programs all the time.
fn restart_pending() -> bool {
    [
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending",
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired",
    ]
    .iter()
    .any(|key| LOCAL_MACHINE.open(key).is_ok())
}

/// Reads the history that Windows keeps. This does not search for updates.
fn history() -> Result<Vec<InstalledUpdate>> {
    // SAFETY: COM is started by the calling thread.
    unsafe {
        let session: IUpdateSession = CoCreateInstance(&UpdateSession, None, CLSCTX_INPROC_SERVER)?;
        let searcher = session.CreateUpdateSearcher()?;
        let count = searcher.GetTotalHistoryCount()?.min(LATEST);
        if count == 0 {
            return Ok(Vec::new());
        }
        let entries = searcher.QueryHistory(0, count)?;
        let mut updates = Vec::new();
        for index in 0..entries.Count()? {
            let entry = entries.get_Item(index)?;
            let title = entry.Title()?.to_string();
            let from_store = entry.ServiceID()?.to_string().eq_ignore_ascii_case(STORE_SERVICE);
            if entry.Operation()? != uoInstallation || from_store || DAILY_UPDATES.iter().any(|kb| title.contains(kb)) {
                continue;
            }
            let result = entry.ResultCode()?;
            if result == orcNotStarted || result == orcInProgress {
                continue;
            }
            updates.push(InstalledUpdate {
                at: from_ole_date(entry.Date()?),
                title,
                succeeded: result == orcSucceeded || result == orcSucceededWithErrors,
                error: Some(entry.HResult()? as u32).filter(|e| *e != 0),
            });
        }
        Ok(updates)
    }
}

/// OLE dates count days since 30 December 1899.
fn from_ole_date(days: f64) -> i64 {
    const UNIX_EPOCH_DAYS: f64 = 25_569.0;
    ((days - UNIX_EPOCH_DAYS) * 86_400.0) as i64
}
