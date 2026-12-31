//! Shared pieces: strings, handles, COM and WMI.

use sentinal_core::probe::Probe;
use std::collections::HashMap;
use windows::Win32::Foundation::{CloseHandle, E_ACCESSDENIED, ERROR_ACCESS_DENIED, HANDLE, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize, EOAC_NONE,
    RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::{VARIANT, VT_BSTR};
use windows::Win32::System::Wmi::{
    IWbemLocator, WBEM_E_ACCESS_DENIED, WBEM_E_INVALID_NAMESPACE, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WbemLocator,
};
use windows::core::{BSTR, Error, PCWSTR, Result};

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Text up to the first NUL.
pub fn from_wide(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

/// # Safety
/// `text` must be null or point to a NUL-terminated string.
pub unsafe fn from_pointer(text: *const u16) -> String {
    // SAFETY: guaranteed by the caller.
    if text.is_null() { String::new() } else { unsafe { PCWSTR(text).to_string() }.unwrap_or_default() }
}

pub struct Handle(pub HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this value and closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub fn is_access_denied(error: &Error) -> bool {
    error.code() == E_ACCESSDENIED || error.code() == ERROR_ACCESS_DENIED.to_hresult()
}

/// An error as a probe, with "access denied" told apart. `what` completes
/// "Needs administrator rights: ...".
pub fn failed<T>(error: Error, what: &str) -> Probe<T> {
    if is_access_denied(&error) { Probe::NeedsAdmin(what.to_owned()) } else { Probe::Failed(describe(&error)) }
}

pub fn describe(error: &Error) -> String {
    let message = error.message();
    let message = message.trim_end_matches(['.', ' ', '\r', '\n']);
    if message.is_empty() { format!("error 0x{:08X}", error.code().0) } else { format!("{message} (0x{:08X})", error.code().0) }
}

/// Sends one control code and returns how many bytes came back.
pub fn device_io(device: &Handle, code: u32, input: &[u8], output: &mut [u8]) -> Result<usize> {
    let mut returned = 0u32;
    // SAFETY: both buffers outlive the call and their lengths are passed along.
    unsafe {
        DeviceIoControl(
            device.0,
            code,
            Some(input.as_ptr().cast()),
            input.len() as u32,
            Some(output.as_mut_ptr().cast()),
            output.len() as u32,
            Some(&mut returned),
            None,
        )?;
    }
    Ok(returned as usize)
}

/// The bytes of a plain Windows structure.
///
/// # Safety
/// `T` must be a C structure without padding that matters to the reader.
pub unsafe fn as_bytes<T>(value: &T) -> &[u8] {
    // SAFETY: any initialised value can be viewed as bytes for its own lifetime.
    unsafe { std::slice::from_raw_parts((value as *const T).cast(), size_of::<T>()) }
}

/// Reads a structure from the start of a buffer that Windows filled.
///
/// # Safety
/// Every bit pattern must be a valid `T`.
pub unsafe fn read_struct<T>(buffer: &[u8]) -> Option<T> {
    // SAFETY: the length is checked, and the read does not need alignment.
    (buffer.len() >= size_of::<T>()).then(|| unsafe { std::ptr::read_unaligned(buffer.as_ptr().cast()) })
}

/// COM for the current thread, for as long as the value lives.
pub struct Com(bool);

impl Com {
    pub fn start() -> Self {
        // SAFETY: balanced by the drop below, on the same thread.
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Com(result.is_ok() && result != RPC_E_CHANGED_MODE)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
    }
}

pub type WmiRow = HashMap<&'static str, VARIANT>;

/// Runs a fixed WMI query. Used only where Windows has no plainer interface.
pub fn wmi(namespace: &str, query: &str, properties: &[&'static str]) -> Result<Vec<WmiRow>> {
    // SAFETY: COM is started by the calling thread; all pointers passed in
    // outlive the calls.
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let none = BSTR::new();
        let services = locator.ConnectServer(&BSTR::from(namespace), &none, &none, &none, 0, &none, None)?;
        CoSetProxyBlanket(
            &services,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )?;
        let found =
            services.ExecQuery(&BSTR::from("WQL"), &BSTR::from(query), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
        let mut rows = Vec::new();
        loop {
            let mut batch = [None];
            let mut count = 0;
            found.Next(WMI_WAIT_MS, &mut batch, &mut count).ok()?;
            let [Some(object)] = batch else { return Ok(rows) };
            let mut row = WmiRow::new();
            for property in properties {
                let name = wide(property);
                let mut value = VARIANT::default();
                if object.Get(PCWSTR(name.as_ptr()), 0, &mut value, None, None).is_ok() {
                    row.insert(property, value);
                }
            }
            rows.push(row);
        }
    }
}

pub fn text(value: &VARIANT) -> Option<String> {
    // SAFETY: the type tag says which member of the union is valid.
    (value.vt() == VT_BSTR).then(|| unsafe { value.Anonymous.Anonymous.Anonymous.bstrVal.to_string() })
}

const WMI_WAIT_MS: i32 = 20_000;

pub fn wmi_failed<T>(error: Error, what: &str) -> Probe<T> {
    match error.code().0 {
        code if code == WBEM_E_ACCESS_DENIED.0 => Probe::NeedsAdmin(what.to_owned()),
        code if code == WBEM_E_INVALID_NAMESPACE.0 => Probe::Unsupported("this Windows edition does not provide it".into()),
        _ => failed(error, what),
    }
}
