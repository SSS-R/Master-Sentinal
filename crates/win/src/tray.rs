//! The icon in the notification area, and the warnings that appear from it.

use crate::common::wide;
use sentinal_core::brand;
use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFY_ICON_DATA_FLAGS, NOTIFY_ICON_MESSAGE,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    Open,
    Quit,
}

const ON_ICON: u32 = WM_APP + 1;
const SHOW: u32 = WM_APP + 2;
const WARN: u32 = WM_APP + 3;
const WAKE: u32 = WM_APP + 4;
const CLASS: PCWSTR = w!("MasterSentinalTray");
const APP_ICON: u16 = 1;

/// Title and text of the next notification. They do not travel inside the
/// message, because any program may post one.
type Warning = Arc<Mutex<Option<(String, String)>>>;

struct State {
    warning: Warning,
    listener: Box<dyn Fn(TrayEvent)>,
    visible: bool,
    taskbar_created: u32,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Lives on a thread of its own with a hidden window. Dropping it removes the icon.
pub struct Tray {
    window: isize,
    warning: Warning,
}

impl Tray {
    /// `listener` is called on the icon's thread.
    pub fn start(listener: impl Fn(TrayEvent) + Send + 'static) -> Option<Self> {
        let (sender, window) = std::sync::mpsc::channel();
        let warning = Warning::default();
        let shared = warning.clone();
        std::thread::spawn(move || {
            STATE.set(Some(State {
                warning: shared,
                listener: Box::new(listener),
                visible: false,
                // SAFETY: a constant string.
                taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            }));
            let window = create_window();
            if let Some(window) = window {
                accept_from_lower_rights(window);
            }
            let _ = sender.send(window.map(|w| w.0 as isize));
            let mut message = MSG::default();
            // SAFETY: the usual message loop of the thread that owns the window.
            while window.is_some() && unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
                // SAFETY: as above.
                unsafe { DispatchMessageW(&message) };
            }
        });
        window.recv().ok().flatten().map(|window| Tray { window, warning })
    }

    pub fn show(&self, visible: bool) {
        self.post(SHOW, visible as usize);
    }

    /// Shows a notification. Needs a visible icon.
    pub fn warn(&self, title: &str, text: &str) {
        *self.warning.lock().unwrap_or_else(|e| e.into_inner()) = Some((title.to_owned(), text.to_owned()));
        self.post(WARN, 0);
    }

    fn post(&self, message: u32, value: usize) {
        // SAFETY: posting to a window that may be gone fails cleanly.
        let _ = unsafe { PostMessageW(Some(HWND(self.window as *mut _)), message, WPARAM(value), LPARAM(0)) };
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.post(WM_CLOSE, 0);
    }
}

/// Brings the copy that is already running to the front.
pub fn wake_other_copy() -> bool {
    // SAFETY: constant strings; posting to a window that may be gone fails cleanly.
    unsafe {
        let Ok(window) = FindWindowW(CLASS, PCWSTR::null()) else { return false };
        // This copy was just started by the user, so it may hand on the right
        // to come to the front.
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        PostMessageW(Some(window), WAKE, WPARAM(0), LPARAM(0)).is_ok()
    }
}

fn create_window() -> Option<HWND> {
    // SAFETY: the class and its procedure live as long as the program.
    unsafe {
        let instance = GetModuleHandleW(None).ok()?.into();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(on_message), hInstance: instance, lpszClassName: CLASS, ..Default::default() });
        CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, CLASS, WS_OVERLAPPED, 0, 0, 0, 0, None, None, Some(instance), None).ok()
    }
}

/// When this app runs as administrator, Windows holds back messages from
/// normal programs. These two carry no data: one opens the window, the other
/// is Explorer saying that it restarted.
fn accept_from_lower_rights(window: HWND) {
    let taskbar_created = STATE.with_borrow(|s| s.as_ref().map_or(0, |s| s.taskbar_created));
    for message in [WAKE, taskbar_created] {
        // SAFETY: the window belongs to this thread.
        let _ = unsafe { ChangeWindowMessageFilterEx(window, message, MSGFLT_ALLOW, None) };
    }
}

fn tell(event: TrayEvent) {
    STATE.with_borrow(|state| {
        if let Some(state) = state {
            (state.listener)(event);
        }
    });
}

unsafe extern "system" fn on_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        ON_ICON => match lparam.0 as u32 & 0xffff {
            WM_LBUTTONUP | NIN_BALLOONUSERCLICK => tell(TrayEvent::Open),
            WM_RBUTTONUP => menu(window),
            _ => {}
        },
        WAKE => tell(TrayEvent::Open),
        SHOW => {
            let visible = wparam.0 != 0;
            let changed = STATE.with_borrow_mut(|s| s.as_mut().is_some_and(|s| std::mem::replace(&mut s.visible, visible) != visible));
            if changed {
                notify(window, if visible { NIM_ADD } else { NIM_DELETE }, None);
            }
        }
        WARN => {
            let warning = STATE.with_borrow(|s| s.as_ref().and_then(|s| s.warning.lock().unwrap_or_else(|e| e.into_inner()).take()));
            if let Some(warning) = warning {
                notify(window, NIM_MODIFY, Some(&warning));
            }
        }
        WM_CLOSE => {
            notify(window, NIM_DELETE, None);
            // SAFETY: the window belongs to this thread.
            let _ = unsafe { DestroyWindow(window) };
        }
        // SAFETY: ends this thread's message loop.
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        // Explorer restarted and lost all icons.
        other if STATE.with_borrow(|s| s.as_ref().is_some_and(|s| s.visible && s.taskbar_created == other)) => {
            notify(window, NIM_ADD, None)
        }
        // SAFETY: the default for everything else.
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;

fn notify(window: HWND, action: NOTIFY_ICON_MESSAGE, warning: Option<&(String, String)>) {
    let mut data = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window, uID: 1, ..Default::default() };
    data.uFlags = NOTIFY_ICON_DATA_FLAGS(NIF_MESSAGE.0 | NIF_ICON.0 | NIF_TIP.0);
    data.uCallbackMessage = ON_ICON;
    // SAFETY: the icon is a resource of this program, shared and never freed.
    data.hIcon = unsafe {
        GetModuleHandleW(None).and_then(|m| LoadIconW(Some(m.into()), PCWSTR(APP_ICON as usize as *const u16))).unwrap_or_default()
    };
    copy(brand::PRODUCT, &mut data.szTip);
    if let Some((title, text)) = warning {
        data.uFlags |= NIF_INFO;
        data.dwInfoFlags = NIIF_WARNING;
        copy(title, &mut data.szInfoTitle);
        copy(text, &mut data.szInfo);
    }
    // SAFETY: the structure carries its size.
    let _ = unsafe { Shell_NotifyIconW(action, &data) };
}

/// Cuts the text to the space there is and always ends it with a NUL.
fn copy(text: &str, target: &mut [u16]) {
    let room = target.len() - 1;
    for (slot, unit) in target.iter_mut().zip(wide(text).into_iter().take(room)) {
        *slot = unit;
    }
}

fn menu(window: HWND) {
    const OPEN: usize = 1;
    const QUIT: usize = 2;
    // SAFETY: the menu is owned here and destroyed once.
    let chosen = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, OPEN, &HSTRING::from(format!("Open {}", brand::PRODUCT)));
        let _ = AppendMenuW(menu, MF_STRING, QUIT, w!("Quit"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this, the menu stays open when the user clicks elsewhere.
        let _ = SetForegroundWindow(window);
        let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, at.x, at.y, None, window, None);
        let _ = DestroyMenu(menu);
        chosen.0 as usize
    };
    match chosen {
        OPEN => tell(TrayEvent::Open),
        QUIT => tell(TrayEvent::Quit),
        _ => {}
    }
}
