//! What starts with Windows.

use crate::common::*;
use sentinal_core::model::{Service, StartupItem};
use sentinal_core::probe::Probe;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ};
use windows::Win32::System::Services::*;
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{Interface, PCWSTR, Result};
use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

const RUN: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
const RUN_32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const STORE_APPS: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";

pub fn items() -> Probe<Vec<StartupItem>> {
    let mut items = Vec::new();
    for (root, key, approved, location) in [
        (CURRENT_USER, RUN, "Run", "Registry, this user"),
        (LOCAL_MACHINE, RUN, "Run", "Registry, all users"),
        (LOCAL_MACHINE, RUN_32, "Run32", "Registry, all users (32-bit)"),
    ] {
        items.extend(registry_items(root, key, approved, location));
    }
    for (root, base, location) in
        [(CURRENT_USER, "APPDATA", "Startup folder, this user"), (LOCAL_MACHINE, "PROGRAMDATA", "Startup folder, all users")]
    {
        items.extend(folder_items(root, base, location));
    }
    items.extend(store_items());
    items.sort_by_key(|i| (!i.enabled, i.name.to_lowercase()));
    Probe::Ok(items)
}

/// Task Manager stores its on/off switch here: an even first byte means on.
fn switched_off(root: &Key, kind: &str) -> Vec<String> {
    let Ok(key) = root.open(format!(r"{APPROVED}\{kind}")) else { return Vec::new() };
    let Ok(values) = key.values() else { return Vec::new() };
    values.filter(|(_, value)| value.first().is_some_and(|b| b % 2 == 1)).map(|(name, _)| name).collect()
}

fn registry_items(root: &Key, key: &str, approved: &str, location: &str) -> Vec<StartupItem> {
    let Ok(key) = root.open(key) else { return Vec::new() };
    let Ok(values) = key.values() else { return Vec::new() };
    let off = switched_off(root, approved);
    values
        .filter(|(name, _)| !name.is_empty())
        .filter_map(|(name, value)| Some((name, String::try_from(value).ok()?)))
        .map(|(name, command)| {
            let path = program_in(&expand(&command));
            item(!off.contains(&name), name, command, path, location)
        })
        .collect()
}

fn folder_items(root: &Key, base: &str, location: &str) -> Vec<StartupItem> {
    let Some(base) = std::env::var_os(base) else { return Vec::new() };
    let folder = PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs\Startup");
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let off = switched_off(root, "StartupFolder");
    entries
        .flatten()
        .filter(|e| !e.file_name().eq_ignore_ascii_case("desktop.ini"))
        .map(|entry| {
            let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
            let is_link = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
            let target = if is_link { link_target(&path).ok().filter(|t| !t.as_os_str().is_empty()) } else { Some(path.clone()) };
            let command = target.as_ref().unwrap_or(&path).display().to_string();
            let shown = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| name.clone());
            item(!off.contains(&name), shown, command, target, location)
        })
        .collect()
}

fn item(enabled: bool, name: String, command: String, path: Option<PathBuf>, location: &str) -> StartupItem {
    let missing = path.as_ref().is_some_and(|p| p.is_absolute() && matches!(p.try_exists(), Ok(false)));
    StartupItem {
        name,
        command,
        publisher: path.as_deref().filter(|_| !missing).and_then(publisher).unwrap_or_default(),
        path: path.map(|p| p.display().to_string()),
        location: location.into(),
        enabled,
        file_missing: missing,
    }
}

/// Startup tasks of apps from the Microsoft Store.
fn store_items() -> Vec<StartupItem> {
    const ON: [u32; 2] = [2, 4];
    let mut items = Vec::new();
    let Ok(apps) = CURRENT_USER.open(STORE_APPS) else { return items };
    for package in apps.keys().into_iter().flatten() {
        let Ok(package_key) = apps.open(&package) else { continue };
        for task in package_key.keys().into_iter().flatten() {
            let Ok(state) = package_key.open(&task).and_then(|k| k.get_u32("State")) else { continue };
            // `Publisher.AppName_hash`
            let app = package.split('_').next().unwrap_or(&package);
            let name = app.split_once('.').map_or(app, |(_, name)| name);
            items.push(StartupItem {
                name: name.into(),
                command: package.clone(),
                location: "Microsoft Store app".into(),
                enabled: ON.contains(&state),
                ..Default::default()
            });
        }
    }
    items
}

fn expand(command: &str) -> String {
    let mut parts = command.split('%');
    let mut out = parts.next().unwrap_or("").to_owned();
    let rest: Vec<_> = parts.collect();
    for (i, part) in rest.iter().enumerate() {
        // Odd pieces lie between two percent signs.
        match (i % 2 == 0 && i + 1 < rest.len()).then(|| std::env::var(part).ok()).flatten() {
            Some(value) => out.push_str(&value),
            None if i % 2 == 0 => {
                out.push('%');
                out.push_str(part);
                if i + 1 < rest.len() {
                    out.push('%');
                }
            }
            None => out.push_str(part),
        }
    }
    out
}

/// The program at the start of a command line. Without quotes, the path may
/// itself contain spaces, so try each longer piece until a file fits.
fn program_in(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    if let Some(quoted) = command.strip_prefix('"') {
        return quoted.split('"').next().filter(|p| !p.is_empty()).map(PathBuf::from);
    }
    let ends = command.match_indices(' ').map(|(at, _)| at).chain([command.len()]);
    ends.map(|end| Path::new(&command[..end])).find(|p| p.is_file()).map(Path::to_path_buf).or_else(|| {
        let end = command.to_ascii_lowercase().find(".exe")? + 4;
        Some(PathBuf::from(&command[..end]))
    })
}

fn link_target(link: &Path) -> Result<PathBuf> {
    let link = wide(&link.display().to_string());
    let mut target = [0u16; 1024];
    // SAFETY: COM is started by the calling thread; the slice carries its length.
    unsafe {
        let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shortcut.cast::<IPersistFile>()?.Load(PCWSTR(link.as_ptr()), STGM_READ)?;
        shortcut.GetPath(&mut target, std::ptr::null_mut(), 0)?;
    }
    Ok(from_wide(&target).into())
}

/// The company named in the file's own properties. This is what the file says
/// about itself, not a checked signature.
fn publisher(path: &Path) -> Option<String> {
    let path = wide(&path.display().to_string());
    let path = PCWSTR(path.as_ptr());
    // SAFETY: the block is as large as Windows asked for, and results point
    // into it while it is alive.
    unsafe {
        let size = GetFileVersionInfoSizeW(path, None);
        if size == 0 {
            return None;
        }
        let mut block = vec![0u8; size as usize];
        GetFileVersionInfoW(path, None, size, block.as_mut_ptr().cast()).ok()?;
        let value = |name: &str| {
            let (name, mut found, mut length) = (wide(name), std::ptr::null_mut(), 0u32);
            VerQueryValueW(block.as_ptr().cast(), PCWSTR(name.as_ptr()), &mut found, &mut length)
                .as_bool()
                .then_some((found, length))
                .filter(|(_, l)| *l > 0)
        };
        let (translation, length) = value(r"\VarFileInfo\Translation")?;
        if length < 4 {
            return None;
        }
        let [language, codepage] = translation.cast::<[u16; 2]>().read_unaligned();
        let (company, _) = value(&format!(r"\StringFileInfo\{language:04x}{codepage:04x}\CompanyName"))?;
        Some(from_pointer(company.cast())).map(|c| c.trim().to_owned()).filter(|c| !c.is_empty())
    }
}

// ----------------------------------------------------------------- services

pub struct ServiceHandle(SC_HANDLE);

impl Drop for ServiceHandle {
    fn drop(&mut self) {
        // SAFETY: owned and closed once.
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

pub fn service_manager() -> Result<ServiceHandle> {
    // SAFETY: no strings are passed.
    unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ENUMERATE_SERVICE) }.map(ServiceHandle)
}

pub struct ServiceState {
    pub display_name: String,
    pub running: bool,
    pub exit_code: u32,
}

/// Every service, by its lower-case name.
pub fn services(manager: &ServiceHandle) -> Result<HashMap<String, ServiceState>> {
    let (mut needed, mut count) = (0, 0);
    // SAFETY: the first call only asks for the size.
    let _ = unsafe {
        EnumServicesStatusExW(
            manager.0,
            SC_ENUM_PROCESS_INFO,
            SERVICE_WIN32,
            SERVICE_STATE_ALL,
            None,
            &mut needed,
            &mut count,
            None,
            PCWSTR::null(),
        )
    };
    // Room for services that appear between the two calls.
    let mut buffer = vec![0u64; needed as usize / 8 + 1024];
    // SAFETY: the buffer is viewed as bytes with its true length; the records
    // and the strings they point to lie inside it.
    unsafe {
        let bytes = std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), size_of_val(&buffer[..]));
        EnumServicesStatusExW(
            manager.0,
            SC_ENUM_PROCESS_INFO,
            SERVICE_WIN32,
            SERVICE_STATE_ALL,
            Some(bytes),
            &mut needed,
            &mut count,
            None,
            PCWSTR::null(),
        )?;
        let records = std::slice::from_raw_parts(buffer.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), count as usize);
        Ok(records
            .iter()
            .map(|r| {
                let status = &r.ServiceStatusProcess;
                const SPECIFIC_ERROR: u32 = 1066;
                let state = ServiceState {
                    display_name: from_pointer(r.lpDisplayName.0),
                    running: status.dwCurrentState == SERVICE_RUNNING,
                    exit_code: if status.dwWin32ExitCode == SPECIFIC_ERROR {
                        status.dwServiceSpecificExitCode
                    } else {
                        status.dwWin32ExitCode
                    },
                };
                (from_pointer(r.lpServiceName.0).to_lowercase(), state)
            })
            .collect())
    }
}

pub fn start_type(manager: &ServiceHandle, name: &str) -> Option<SERVICE_START_TYPE> {
    let name = wide(name);
    let mut buffer = [0u64; 1024];
    // SAFETY: strings are NUL-terminated, and the buffer has the largest size
    // that the call documents.
    unsafe {
        let service = ServiceHandle(OpenServiceW(manager.0, PCWSTR(name.as_ptr()), SERVICE_QUERY_CONFIG).ok()?);
        let config = buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
        QueryServiceConfigW(service.0, Some(config), size_of_val(&buffer) as u32, &mut 0).ok()?;
        Some((*config).dwStartType)
    }
}

/// Automatic services that stopped with an error. Services that simply are not
/// needed right now stop without one, and are left out.
pub fn failed_services() -> Probe<Vec<Service>> {
    const NEVER_STARTED: u32 = 1077;
    /// Maps was taken out of Windows 11, and its service fails on every PC.
    const LEFTOVER: &str = "mapsbroker";
    let read = || -> Result<Vec<Service>> {
        let manager = service_manager()?;
        let mut failed: Vec<_> = services(&manager)?
            .into_iter()
            .filter(|(_, s)| !s.running && s.exit_code != 0 && s.exit_code != NEVER_STARTED)
            .filter(|(name, _)| name != LEFTOVER && start_type(&manager, name) == Some(SERVICE_AUTO_START))
            .map(|(name, s)| Service { name, display_name: s.display_name, exit_code: s.exit_code })
            .collect();
        failed.sort_by(|a, b| a.display_name.cmp(&b.display_name));
        Ok(failed)
    };
    read().map_or_else(|error| failed(error, "the list of services"), Probe::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_program_in_a_command_line() {
        assert_eq!(program_in(r#""C:\Some App\a.exe" --tray"#).unwrap(), Path::new(r"C:\Some App\a.exe"));
        assert_eq!(program_in(r"C:\Windows\System32\cmd.exe /c x").unwrap(), Path::new(r"C:\Windows\System32\cmd.exe"));
        assert_eq!(program_in(r"C:\Not There\b.exe -x").unwrap(), Path::new(r"C:\Not There\b.exe"));
        assert_eq!(program_in("rundll32 thing"), None);
    }

    #[test]
    fn expands_variables_and_leaves_stray_percent_signs() {
        assert_eq!(expand(r"%SystemRoot%\a.exe").to_lowercase(), r"c:\windows\a.exe");
        assert_eq!(expand("100% sure"), "100% sure");
        assert_eq!(expand("%NO_SUCH_VARIABLE%x"), "%NO_SUCH_VARIABLE%x");
    }
}
