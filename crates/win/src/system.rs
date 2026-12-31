//! The app's dealings with the desktop: rights, windows, files to open.

use crate::common::*;
use crate::tray;
use sentinal_core::brand;
use sentinal_core::redact::Identity;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::SystemInformation::{GetSystemDirectoryW, GetWindowsDirectoryW};
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FileSaveDialog, IFileSaveDialog, IsUserAnAdmin, SIGDN_FILESYSPATH, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetForegroundWindow, IsIconic, SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow, ShowWindow,
};
use windows::core::{PCWSTR, Result, w};

pub fn is_elevated() -> bool {
    // SAFETY: no arguments.
    unsafe { IsUserAnAdmin() }.as_bool()
}

/// Asks Windows to start this app again as administrator. `false` when the
/// user says no.
pub fn restart_elevated() -> bool {
    let Ok(program) = std::env::current_exe() else { return false };
    let program = wide(&program.display().to_string());
    // SAFETY: strings are NUL-terminated and outlive the call.
    let result = unsafe { ShellExecuteW(None, w!("runas"), PCWSTR(program.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    // Values above 32 mean success; this is how the function has always worked.
    result.0 as usize > 32
}

pub fn system_folder() -> PathBuf {
    let mut buffer = [0u16; 260];
    // SAFETY: the slice carries its length.
    unsafe { GetSystemDirectoryW(Some(&mut buffer)) };
    from_wide(&buffer).into()
}

/// Explorer by its full path, so that no file of the same name can take its place.
fn explorer() -> Command {
    let mut buffer = [0u16; 260];
    // SAFETY: the slice carries its length.
    unsafe { GetWindowsDirectoryW(Some(&mut buffer)) };
    Command::new(PathBuf::from(from_wide(&buffer)).join("explorer.exe"))
}

/// Opens a web page of this project, a settings page or a report in the usual
/// program. Going through Explorer means that a browser does not inherit
/// administrator rights from this app.
pub fn open(target: &str) {
    let _ = explorer().arg(target).spawn();
}

pub fn reveal_in_explorer(path: &str) {
    if !path.contains('"') && Path::new(path).exists() {
        let _ = explorer().raw_arg(format!("/select,\"{path}\"")).spawn();
    }
}

pub fn identity() -> Identity {
    let variable = |name| std::env::var(name).unwrap_or_default();
    Identity { user: variable("USERNAME"), computer: variable("COMPUTERNAME") }
}

/// Keeps a second copy from writing over the first one's history.
pub struct SingleInstance {
    _mutex: Handle,
}

impl SingleInstance {
    /// `None` when another copy runs; that one comes to the front instead.
    pub fn acquire() -> Option<Self> {
        /// A copy that restarts itself as administrator is still closing.
        const PATIENCE_MS: u32 = 3_000;
        let name = wide(&format!("Local\\{}", brand::DATA_DIR));
        // SAFETY: the name is NUL-terminated.
        let mutex = Handle(unsafe { CreateMutexW(None, true, PCWSTR(name.as_ptr())) }.ok()?);
        // SAFETY: read right after the call that sets it.
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            if tray::wake_other_copy() {
                return None;
            }
            // SAFETY: the handle is valid.
            let waited = unsafe { WaitForSingleObject(mutex.0, PATIENCE_MS) };
            if waited != WAIT_OBJECT_0 && waited != WAIT_ABANDONED {
                return None;
            }
        }
        Some(Self { _mutex: mutex })
    }
}

/// Puts this app's own window in front of the others.
pub fn bring_to_front() {
    let title = wide(brand::PRODUCT);
    // SAFETY: the title is NUL-terminated; a window that is gone is an error, not a fault.
    unsafe {
        if let Ok(window) = FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) {
            if IsIconic(window).as_bool() {
                let _ = ShowWindow(window, SW_RESTORE);
            }
            let _ = SetForegroundWindow(window);
        }
    }
}

/// Asks where to save, in front of the window that is in use. `kinds` are (label, extension); the answer names the
/// chosen kind by its position.
pub fn save_dialog(name: &str, kinds: &[(&str, &str)]) -> Option<(PathBuf, usize)> {
    let _com = Com::start();
    let labels: Vec<_> = kinds.iter().map(|(label, extension)| (wide(label), wide(&format!("*.{extension}")))).collect();
    let filters: Vec<_> =
        labels.iter().map(|(l, p)| COMDLG_FILTERSPEC { pszName: PCWSTR(l.as_ptr()), pszSpec: PCWSTR(p.as_ptr()) }).collect();
    let (name, extension) = (wide(name), wide(kinds.first()?.1));
    let ask = || -> Result<(PathBuf, usize)> {
        // SAFETY: strings and filters outlive the dialog.
        unsafe {
            let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetFileTypes(&filters)?;
            dialog.SetDefaultExtension(PCWSTR(extension.as_ptr()))?;
            dialog.SetFileName(PCWSTR(name.as_ptr()))?;
            dialog.Show(Some(GetForegroundWindow()))?;
            let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let text = path.to_string().unwrap_or_default();
            CoTaskMemFree(Some(path.0.cast()));
            Ok((text.into(), dialog.GetFileTypeIndex()? as usize - 1))
        }
    };
    ask().ok()
}
