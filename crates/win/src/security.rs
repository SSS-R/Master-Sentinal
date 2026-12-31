//! Antivirus, firewall, encryption and Secure Boot.

use crate::common::*;
use sentinal_core::model::*;
use sentinal_core::probe::Probe;
use windows::Win32::NetworkManagement::WindowsFirewall::*;
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::SecurityCenter::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
use windows::Win32::UI::Shell::{IShellItem2, SHCreateItemFromParsingName};
use windows::core::{PCWSTR, Result, w};
use windows_registry::LOCAL_MACHINE;

pub fn security() -> Security {
    Security { antivirus: antivirus(), defender: defender(), firewall: firewall(), encryption: encryption(), secure_boot: secure_boot() }
}

fn antivirus() -> Probe<Vec<AntivirusProduct>> {
    let read = || -> Result<Vec<AntivirusProduct>> {
        // SAFETY: COM is started by the calling thread.
        unsafe {
            let list: IWSCProductList = CoCreateInstance(&WSCProductList, None, CLSCTX_INPROC_SERVER)?;
            list.Initialize(WSC_SECURITY_PROVIDER_ANTIVIRUS)?;
            (0..list.Count()?)
                .map(|index| {
                    let product = list.get_Item(index as u32)?;
                    Ok(AntivirusProduct {
                        name: product.ProductName()?.to_string(),
                        active: product.ProductState()? == WSC_SECURITY_PRODUCT_STATE_ON,
                        up_to_date: product.SignatureStatus()? == WSC_SECURITY_PRODUCT_UP_TO_DATE,
                    })
                })
                .collect()
        }
    };
    match read() {
        Ok(products) => Probe::Ok(products),
        Err(error) if is_access_denied(&error) => failed(error, "the list of antivirus products"),
        // Windows Server has no Security Center.
        Err(error) => Probe::Unsupported(format!("Windows Security did not list any: {}", describe(&error))),
    }
}

fn defender() -> Probe<Defender> {
    let rows = wmi(
        r"root\Microsoft\Windows\Defender",
        "SELECT AntivirusEnabled, RealTimeProtectionEnabled, AntivirusSignatureAge, AMRunningMode FROM MSFT_MpComputerStatus",
        &["AntivirusEnabled", "RealTimeProtectionEnabled", "AntivirusSignatureAge", "AMRunningMode"],
    );
    let rows = match rows {
        Ok(rows) => rows,
        Err(error) => return wmi_failed(error, "Defender's status"),
    };
    let Some(row) = rows.first() else { return Probe::Unsupported("Defender is not installed or not running".into()) };
    let flag = |name| row.get(name).and_then(|v: &VARIANT| bool::try_from(v).ok());
    Probe::Ok(Defender {
        antivirus_on: flag("AntivirusEnabled"),
        real_time_on: flag("RealTimeProtectionEnabled"),
        signature_age_days: row.get("AntivirusSignatureAge").and_then(|v| u32::try_from(v).ok()),
        mode: row.get("AMRunningMode").and_then(text).unwrap_or_default(),
    })
}

fn firewall() -> Probe<Vec<FirewallProfile>> {
    let read = || -> Result<Vec<FirewallProfile>> {
        // SAFETY: COM is started by the calling thread.
        unsafe {
            let policy: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)?;
            let in_use = policy.CurrentProfileTypes()?;
            [(NET_FW_PROFILE2_DOMAIN, "Work"), (NET_FW_PROFILE2_PRIVATE, "Private"), (NET_FW_PROFILE2_PUBLIC, "Public")]
                .into_iter()
                .map(|(profile, name)| {
                    Ok(FirewallProfile {
                        name: name.into(),
                        on: policy.get_FirewallEnabled(profile)?.as_bool(),
                        in_use: in_use & profile.0 != 0,
                    })
                })
                .collect()
        }
    };
    read().map_or_else(|error| failed(error, "the firewall's state"), Probe::Ok)
}

/// Explorer shows a padlock on encrypted drives. It takes the state from this
/// shell property, which any user may read, unlike BitLocker's own interface.
fn encryption() -> Probe<Vec<EncryptedVolume>> {
    const FIXED: u32 = 3;
    let mut volumes = Vec::new();
    for letter in 'A'..='Z' {
        let root = wide(&format!("{letter}:\\"));
        // SAFETY: the path is NUL-terminated.
        let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
        if kind != FIXED {
            continue;
        }
        // The property is undocumented, so an unknown value stays unknown.
        let state = match protection(&root) {
            Ok(1 | 6) => Encryption::On,
            Ok(2) => Encryption::Off,
            Ok(3 | 4) => Encryption::InProgress,
            Ok(5) => Encryption::Suspended,
            _ => Encryption::Unknown,
        };
        volumes.push(EncryptedVolume { mount: format!("{letter}:"), state });
    }
    if volumes.iter().all(|v| v.state == Encryption::Unknown) {
        Probe::Unsupported("Windows does not say whether these drives are encrypted".into())
    } else {
        Probe::Ok(volumes)
    }
}

fn protection(root: &[u16]) -> Result<i32> {
    // SAFETY: COM is started by the calling thread, and strings are NUL-terminated.
    unsafe {
        let mut key = Default::default();
        PSGetPropertyKeyFromName(w!("System.Volume.BitLockerProtection"), &mut key)?;
        let item: IShellItem2 = SHCreateItemFromParsingName(PCWSTR(root.as_ptr()), None)?;
        item.GetInt32(&key)
    }
}

fn secure_boot() -> Probe<SecureBoot> {
    let control = r"SYSTEM\CurrentControlSet\Control\SecureBoot";
    let Ok(state) = LOCAL_MACHINE.open(format!(r"{control}\State")).and_then(|k| k.get_u32("UEFISecureBootEnabled")) else {
        return Probe::Unsupported("this PC starts in the old BIOS mode".into());
    };
    let servicing = LOCAL_MACHINE.open(format!(r"{control}\Servicing"));
    let certificates = servicing.as_ref().ok().and_then(|k| k.get_string("UEFICA2023Status").ok()).unwrap_or_default();
    Probe::Ok(SecureBoot {
        on: state != 0,
        certificates_2023: match certificates.as_str() {
            "Updated" => CertUpdate::Updated,
            "InProgress" => CertUpdate::InProgress,
            "NotStarted" => CertUpdate::NotStarted,
            _ => CertUpdate::Unknown,
        },
        update_error: servicing.ok().and_then(|k| k.get_u32("UEFICA2023Error").ok()).filter(|e| *e != 0),
    })
}
