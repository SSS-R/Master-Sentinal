//! Physical drives and the health data they keep about themselves.
//!
//! Everything here reads. NVMe logs come through a documented storage query,
//! ATA attributes through the documented SMART control code.

use crate::common::*;
use sentinal_core::model::{Drive, Smart};
use sentinal_core::probe::Probe;
use sentinal_core::smart;
use std::collections::HashMap;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Ioctl::*;
use windows::core::{PCWSTR, Result};

const MAX_DRIVES: u32 = 32;

pub fn drives() -> Probe<Vec<Drive>> {
    let windows_status = windows_status();
    let mounts = mounts();
    let mut found = Vec::new();
    for index in 0..MAX_DRIVES {
        match open_drive(index, 0) {
            Ok(device) => {
                let mut drive = read_drive(index, &device);
                drive.windows_status = windows_status.get(&index).cloned();
                drive.mounts = mounts.iter().filter(|(_, disk)| *disk == index).map(|(letter, _)| letter.clone()).collect();
                found.push(drive);
            }
            Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => {}
            Err(error) if found.is_empty() && is_access_denied(&error) => return failed(error, "the list of drives"),
            Err(_) => {}
        }
    }
    if found.is_empty() { Probe::Failed("Windows lists no drives".into()) } else { Probe::Ok(found) }
}

/// `access` 0 is enough for storage queries and needs no administrator rights.
fn open_drive(index: u32, access: u32) -> Result<Handle> {
    open_device(&format!(r"\\.\PhysicalDrive{index}"), access)
}

fn open_device(path: &str, access: u32) -> Result<Handle> {
    let path = wide(path);
    // SAFETY: the path is NUL-terminated and outlives the call.
    unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
        .map(Handle)
    }
}

fn read_drive(index: u32, device: &Handle) -> Drive {
    let mut drive = Drive { index, bus: "Unknown".into(), ..Default::default() };
    let mut bus = BusTypeUnknown;
    let mut buffer = [0u8; 1024];
    if query(device, StorageDeviceProperty, &mut buffer).is_ok() {
        // SAFETY: the descriptor is plain integers and offsets.
        if let Some(head) = unsafe { read_struct::<STORAGE_DEVICE_DESCRIPTOR>(&buffer) } {
            let text = |offset: u32| ascii(&buffer, offset as usize);
            // USB bridges put the maker in one field and the model in another.
            drive.model = format!("{} {}", text(head.VendorIdOffset), text(head.ProductIdOffset)).trim().to_owned();
            drive.serial = text(head.SerialNumberOffset);
            drive.firmware = text(head.ProductRevisionOffset);
            bus = head.BusType;
            drive.bus = bus_name(bus).into();
        }
    }
    let mut geometry = [0u8; 256];
    if device_io(device, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], &mut geometry).is_ok() {
        // SAFETY: plain integers.
        drive.size = unsafe { read_struct::<DISK_GEOMETRY_EX>(&geometry) }.map_or(0, |g| g.DiskSize as u64);
    }
    let mut seek = [0u8; 16];
    drive.is_ssd = if bus == BusTypeNvme {
        Some(true)
    } else if query(device, StorageDeviceSeekPenaltyProperty, &mut seek).is_ok() {
        Some(seek[8] == 0)
    } else {
        None
    };
    drive.smart = read_smart(index, device, bus);
    drive.temperature_c = match drive.smart.ok() {
        Some(Smart::Nvme(n)) => n.temperature_c,
        Some(Smart::Ata(a)) => a.temperature_c(),
        None => None,
    }
    .or_else(|| temperature(device));
    drive
}

fn query(device: &Handle, property: STORAGE_PROPERTY_ID, output: &mut [u8]) -> Result<usize> {
    let request = STORAGE_PROPERTY_QUERY { PropertyId: property, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
    // SAFETY: a plain C structure.
    device_io(device, IOCTL_STORAGE_QUERY_PROPERTY, unsafe { as_bytes(&request) }, output)
}

fn ascii(buffer: &[u8], offset: usize) -> String {
    if offset == 0 || offset >= buffer.len() {
        return String::new();
    }
    let text = &buffer[offset..];
    let end = text.iter().position(|b| *b == 0).unwrap_or(text.len());
    String::from_utf8_lossy(&text[..end]).trim().to_owned()
}

#[allow(non_upper_case_globals)]
fn bus_name(bus: STORAGE_BUS_TYPE) -> &'static str {
    match bus {
        BusTypeNvme => "NVMe",
        BusTypeSata => "SATA",
        BusTypeAta => "ATA",
        BusTypeUsb => "USB",
        BusTypeRAID => "RAID",
        BusTypeSas => "SAS",
        BusTypeScsi => "SCSI",
        BusTypeSd | BusTypeMmc => "Memory card",
        BusTypeVirtual | BusTypeFileBackedVirtual => "Virtual",
        BusTypeSpaces => "Storage Spaces",
        _ => "Unknown",
    }
}

#[allow(non_upper_case_globals)]
fn read_smart(index: u32, device: &Handle, bus: STORAGE_BUS_TYPE) -> Probe<Smart> {
    match bus {
        BusTypeNvme => match read_nvme(device) {
            Err(error) if is_access_denied(&error) => match open_drive(index, (GENERIC_READ | GENERIC_WRITE).0) {
                Ok(device) => decode_nvme(read_nvme(&device)),
                Err(error) => failed(error, "the drive's health log"),
            },
            log => decode_nvme(log),
        },
        BusTypeSata | BusTypeAta => match open_drive(index, (GENERIC_READ | GENERIC_WRITE).0) {
            Ok(device) => read_ata(index, &device),
            Err(error) => failed(error, "SMART data of SATA drives"),
        },
        BusTypeUsb => {
            Probe::Unsupported("USB adapters hide the drive's health data, and this version does not try to get around that".into())
        }
        // Some Intel controllers pass the question on to an NVMe drive.
        BusTypeRAID if read_nvme(device).is_ok_and(|log| smart::parse_nvme(&log).is_ok()) => decode_nvme(read_nvme(device)),
        BusTypeRAID => Probe::Unsupported("the drive sits behind a RAID or Intel VMD controller, which hides its health data".into()),
        BusTypeVirtual | BusTypeFileBackedVirtual | BusTypeSpaces => Probe::Unsupported("this is a virtual drive".into()),
        _ => Probe::Unsupported(format!("drives on this kind of connection ({}) are not read yet", bus_name(bus))),
    }
}

fn decode_nvme(log: Result<Vec<u8>>) -> Probe<Smart> {
    match log {
        Ok(log) => smart::parse_nvme(&log).map(Smart::Nvme).into(),
        Err(error) => failed(error, "the drive's health log"),
    }
}

/// Layout from Microsoft's "Working with NVMe drives".
fn read_nvme(device: &Handle) -> Result<Vec<u8>> {
    const LOG_LEN: usize = 512;
    const HEADER: usize = std::mem::offset_of!(STORAGE_PROPERTY_QUERY, AdditionalParameters);
    const SPECIFIC: usize = size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>();
    const HEALTH_LOG_PAGE: u32 = 2;

    let mut buffer = vec![0u8; HEADER + SPECIFIC + LOG_LEN];
    let head = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProtocolSpecificProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let request = STORAGE_PROTOCOL_SPECIFIC_DATA {
        ProtocolType: ProtocolTypeNvme,
        DataType: NVMeDataTypeLogPage.0 as u32,
        ProtocolDataRequestValue: HEALTH_LOG_PAGE,
        ProtocolDataOffset: SPECIFIC as u32,
        ProtocolDataLength: LOG_LEN as u32,
        ..Default::default()
    };
    // SAFETY: plain C structures.
    unsafe {
        buffer[..HEADER].copy_from_slice(&as_bytes(&head)[..HEADER]);
        buffer[HEADER..HEADER + SPECIFIC].copy_from_slice(as_bytes(&request));
    }
    let input = buffer.clone();
    let returned = device_io(device, IOCTL_STORAGE_QUERY_PROPERTY, &input, &mut buffer)?;
    // The answer has the same shape: version and size, the request, the log.
    // SAFETY: plain integers.
    let answer = unsafe { read_struct::<STORAGE_PROTOCOL_SPECIFIC_DATA>(&buffer[HEADER..]) }.unwrap_or_default();
    let start = HEADER.saturating_add(answer.ProtocolDataOffset as usize);
    let end = start.saturating_add(answer.ProtocolDataLength as usize).min(returned);
    Ok(buffer.get(start..end).unwrap_or_default().to_vec())
}

const SMART_READ_DATA: u8 = 0xD0;
const SMART_READ_THRESHOLDS: u8 = 0xD1;

fn read_ata(index: u32, device: &Handle) -> Probe<Smart> {
    let data = match ata_page(index, device, SMART_READ_DATA) {
        Ok(data) => data,
        Err(error) => return failed(error, "SMART data of SATA drives"),
    };
    let thresholds = ata_page(index, device, SMART_READ_THRESHOLDS).ok();
    smart::parse_ata(&data, thresholds.as_deref()).map(Smart::Ata).into()
}

fn ata_page(index: u32, device: &Handle, feature: u8) -> Result<Vec<u8>> {
    const PAGE: usize = 512;
    const HEADER: usize = std::mem::offset_of!(SENDCMDOUTPARAMS, bBuffer);
    let request = SENDCMDINPARAMS {
        cBufferSize: PAGE as u32,
        irDriveRegs: IDEREGS {
            bFeaturesReg: feature,
            bSectorCountReg: 1,
            bSectorNumberReg: 1,
            // The signature that marks a SMART command.
            bCylLowReg: 0x4F,
            bCylHighReg: 0xC2,
            bDriveHeadReg: 0xA0,
            bCommandReg: 0xB0,
            bReserved: 0,
        },
        bDriveNumber: index as u8,
        ..Default::default()
    };
    let mut output = vec![0u8; HEADER + PAGE];
    // SAFETY: a plain C structure.
    let returned = device_io(device, SMART_RCV_DRIVE_DATA, unsafe { as_bytes(&request) }, &mut output)?;
    Ok(output[HEADER.min(returned)..returned].to_vec())
}

/// For drives whose own data could not be read.
fn temperature(device: &Handle) -> Option<f32> {
    const NOT_REPORTED: i16 = i16::MIN;
    let mut buffer = [0u8; 512];
    query(device, StorageDeviceTemperatureProperty, &mut buffer).ok()?;
    // SAFETY: plain integers.
    let answer = unsafe { read_struct::<STORAGE_TEMPERATURE_DATA_DESCRIPTOR>(&buffer) }?;
    let value = answer.TemperatureInfo[0].Temperature;
    (answer.InfoCount > 0 && value != NOT_REPORTED && value > 0).then_some(value as f32)
}

/// Which volume letters sit on which drive.
fn mounts() -> Vec<(String, u32)> {
    let mut found = Vec::new();
    for letter in 'A'..='Z' {
        let mut buffer = [0u8; 1024];
        let Ok(volume) = open_device(&format!(r"\\.\{letter}:"), 0) else { continue };
        if device_io(&volume, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], &mut buffer).is_err() {
            continue;
        }
        // SAFETY: plain integers.
        let Some(head) = (unsafe { read_struct::<VOLUME_DISK_EXTENTS>(&buffer) }) else { continue };
        let first = std::mem::offset_of!(VOLUME_DISK_EXTENTS, Extents);
        for i in 0..head.NumberOfDiskExtents as usize {
            let at = first + i * size_of::<DISK_EXTENT>();
            // SAFETY: plain integers; the length is checked by `read_struct`.
            let Some(extent) = buffer.get(at..).and_then(|b| unsafe { read_struct::<DISK_EXTENT>(b) }) else { break };
            found.push((format!("{letter}:"), extent.DiskNumber));
        }
    }
    found.dedup();
    found
}

/// The verdict that Windows itself shows in Settings, by drive number.
fn windows_status() -> HashMap<u32, String> {
    let rows =
        wmi(r"root\Microsoft\Windows\Storage", "SELECT DeviceId, HealthStatus FROM MSFT_PhysicalDisk", &["DeviceId", "HealthStatus"]);
    let read = |row: &WmiRow| {
        let id: u32 = row.get("DeviceId").and_then(text)?.parse().ok()?;
        let status = match i32::try_from(row.get("HealthStatus")?).ok()? {
            0 => "Healthy",
            1 => "Warning",
            2 => "Unhealthy",
            _ => return None,
        };
        Some((id, status.to_owned()))
    };
    rows.unwrap_or_default().iter().filter_map(read).collect()
}
