//! The app's dealings with the desktop: rights, windows, files to open.

use crate::common::*;
use crate::tray;
use sentinal_core::brand;
use sentinal_core::redact::Identity;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::SystemInformation::{GetSystemDirectoryW, GetWindowsDirectoryW};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileSaveDialog, IFileSaveDialog, IsUserAnAdmin, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
    SHQueryUserNotificationState, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetForegroundWindow, GetWindowRect, IsIconic, IsZoomed, MB_ICONERROR, MessageBoxW, SW_RESTORE, SW_SHOWNORMAL,
    SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos, ShowWindow,
};
use windows::core::{PCWSTR, Result, w};
use windows_registry::CURRENT_USER;

pub fn is_elevated() -> bool {
    // SAFETY: no arguments.
    unsafe { IsUserAnAdmin() }.as_bool()
}

/// Whether a game, film or presentation fills the screen.
pub fn in_full_screen() -> bool {
    // SAFETY: no arguments.
    let state = unsafe { SHQueryUserNotificationState() };
    state.is_ok_and(|s| [QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE].contains(&s))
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

const SIGN_IN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Starts the app without its window.
pub const BACKGROUND: &str = "--background";

fn sign_in_command() -> Option<String> {
    Some(format!("\"{}\" {BACKGROUND}", std::env::current_exe().ok()?.display()))
}

/// Whether Windows starts this copy of the app when the user signs in.
pub fn starts_at_sign_in() -> bool {
    let command = CURRENT_USER.open(SIGN_IN_KEY).and_then(|key| key.get_string(brand::DATA_DIR)).ok();
    command.is_some() && command == sign_in_command()
}

pub fn start_at_sign_in(on: bool) {
    let (Ok(key), Some(command)) = (CURRENT_USER.create(SIGN_IN_KEY), sign_in_command()) else { return };
    // The switch on the screen shows what is really there afterwards.
    let _ = if on { key.set_string(brand::DATA_DIR, command) } else { key.remove_value(brand::DATA_DIR) };
}

/// Without this, a fault would close the app without a word.
pub fn show_crashes() {
    std::panic::set_hook(Box::new(|fault| {
        let text = wide(&format!("{} has a fault and must close.\n\n{fault}\n\nPlease report it at {}", brand::PRODUCT, brand::ISSUES_URL));
        let title = wide(brand::PRODUCT);
        // SAFETY: both strings are NUL-terminated and outlive the call.
        unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), PCWSTR(title.as_ptr()), MB_ICONERROR) };
    }));
}

/// Keeps a second copy from writing over the first one's history.
pub struct SingleInstance {
    _mutex: Handle,
}

impl SingleInstance {
    /// `None` when another copy runs; that one comes to the front instead.
    pub fn acquire() -> Option<Self> {
        /// A copy that restarts itself as administrator is still closing.
        const PATIENCE: Duration = Duration::from_secs(3);
        let name = wide(&format!("Local\\{}", brand::DATA_DIR));
        let start = Instant::now();
        loop {
            // The mutex is gone once the last copy has closed, so being the one
            // that makes it is enough. A copy with more rights than this one
            // refuses to share it.
            // SAFETY: the name is NUL-terminated.
            let mutex = unsafe { CreateMutexW(None, true, PCWSTR(name.as_ptr())) }.map(Handle);
            // SAFETY: read right after the call that sets it.
            let is_new = unsafe { GetLastError() } != ERROR_ALREADY_EXISTS;
            match mutex {
                Ok(mutex) if is_new => return Some(Self { _mutex: mutex }),
                _ if tray::wake_other_copy() || start.elapsed() > PATIENCE => return None,
                _ => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }
}

fn own_window() -> Option<HWND> {
    let title = wide(brand::PRODUCT);
    // SAFETY: the title is NUL-terminated.
    unsafe { FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) }.ok()
}

/// Puts this app's own window in front of the others.
pub fn bring_to_front() {
    let Some(window) = own_window() else { return };
    // SAFETY: a window that is gone is an error, not a fault.
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindow(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
    }
}

/// Shrinks and moves the window where the screen has no room for all of it, as
/// on many laptops.
pub fn fit_to_screen() {
    let Some(window) = own_window() else { return };
    let (mut now, mut screen) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
    // SAFETY: both structures outlive the calls, and the second carries its size.
    unsafe {
        if IsIconic(window).as_bool()
            || IsZoomed(window).as_bool()
            || GetWindowRect(window, &mut now).is_err()
            || !GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut screen).as_bool()
        {
            return;
        }
        let room = screen.rcWork;
        let width = (now.right - now.left).min(room.right - room.left);
        let height = (now.bottom - now.top).min(room.bottom - room.top);
        let (left, top) = (now.left.clamp(room.left, room.right - width), now.top.clamp(room.top, room.bottom - height));
        if (RECT { left, top, right: left + width, bottom: top + height }) != now {
            let _ = SetWindowPos(window, None, left, top, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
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
