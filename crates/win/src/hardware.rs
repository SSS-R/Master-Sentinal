//! What the PC is made of.

use crate::common::*;
use sentinal_core::model::*;
use sentinal_core::probe::Probe;
use sentinal_core::smbios;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount};
use windows::core::PCWSTR;
use windows_registry::LOCAL_MACHINE;

pub fn hardware() -> Probe<Hardware> {
    let mut hw = match smbios_table() {
        Some(table) => smbios::parse(&table),
        None => return Probe::Failed("the firmware tables are empty".into()),
    };
    if let Ok(key) = LOCAL_MACHINE.open(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0") {
        hw.cpu_name = key.get_string("ProcessorNameString").unwrap_or_default().trim().to_owned();
        hw.base_clock_mhz = key.get_u32("~MHz").unwrap_or(0);
    }
    // SAFETY: no pointers involved.
    hw.threads = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
    hw.cores = physical_cores().unwrap_or(hw.threads);
    hw.computer_name = std::env::var("COMPUTERNAME").unwrap_or_default();
    Probe::Ok(hw)
}

fn smbios_table() -> Option<Vec<u8>> {
    const HEADER: usize = 8;
    let provider = FIRMWARE_TABLE_PROVIDER(u32::from_be_bytes(*b"RSMB"));
    // SAFETY: the slice carries its length.
    let size = unsafe { GetSystemFirmwareTable(provider, 0, None) } as usize;
    let mut data = vec![0u8; size];
    // SAFETY: as above.
    let written = unsafe { GetSystemFirmwareTable(provider, 0, Some(&mut data)) } as usize;
    (written > HEADER && written <= size).then(|| data[HEADER..written].to_vec())
}

fn physical_cores() -> Option<u32> {
    let mut size = 0;
    // SAFETY: the first call only asks for the size.
    let _ = unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, None, &mut size) };
    let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: the buffer is at least `size` bytes and aligned.
    unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, Some(buffer.as_mut_ptr().cast()), &mut size) }.ok()?;
    let start = buffer.as_ptr().cast::<u8>();
    let (mut at, mut cores) = (0usize, 0);
    while at + 8 <= size as usize {
        // SAFETY: each record starts with its relation and its own size.
        let length = unsafe { start.add(at + 4).cast::<u32>().read_unaligned() } as usize;
        if length == 0 {
            break;
        }
        cores += 1;
        at += length;
    }
    Some(cores)
}

pub fn windows_info() -> Probe<WindowsInfo> {
    let read = || -> windows_registry::Result<WindowsInfo> {
        let key = LOCAL_MACHINE.open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")?;
        let build: u32 = key.get_string("CurrentBuildNumber")?.parse().unwrap_or(0);
        let mut name = key.get_string("ProductName")?;
        // Windows 11 still calls itself Windows 10 here.
        if build >= 22000 {
            name = name.replace("Windows 10", "Windows 11");
        }
        Ok(WindowsInfo {
            name,
            release: key.get_string("DisplayVersion").unwrap_or_default(),
            build,
            revision: key.get_u32("UBR").unwrap_or(0),
            edition_id: key.get_string("EditionID").unwrap_or_default(),
            installed_at: key.get_u32("InstallDate").ok().map(i64::from),
            fast_startup: LOCAL_MACHINE
                .open(r"SYSTEM\CurrentControlSet\Control\Session Manager\Power")
                .and_then(|k| k.get_u32("HiberbootEnabled"))
                .ok()
                .map(|v| v != 0),
        })
    };
    read().into()
}

/// A device list that closes itself.
struct DeviceList(HDEVINFO);

impl Drop for DeviceList {
    fn drop(&mut self) {
        // SAFETY: opened once by the functions below, closed once here.
        let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

pub fn device_problems() -> Probe<Vec<DeviceProblem>> {
    // SAFETY: the list handle is valid until it is dropped, and structures
    // carry their size as the interface requires.
    unsafe {
        let list = match SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_ALLCLASSES | DIGCF_PRESENT) {
            Ok(list) => DeviceList(list),
            Err(error) => return failed(error, "the device list"),
        };
        let mut problems = Vec::new();
        for index in 0.. {
            let mut device = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInfo(list.0, index, &mut device).is_err() {
                break;
            }
            let (mut status, mut problem) = (CM_DEVNODE_STATUS_FLAGS(0), CM_PROB(0));
            let read = CM_Get_DevNode_Status(&mut status, &mut problem, device.DevInst, 0);
            if read == CR_SUCCESS && status.contains(DN_HAS_PROBLEM) {
                let name = device_text(&list, &device, SPDRP_FRIENDLYNAME)
                    .or_else(|| device_text(&list, &device, SPDRP_DEVICEDESC))
                    .unwrap_or_else(|| "Unknown device".into());
                problems.push(DeviceProblem { name, code: problem.0 });
            }
        }
        Probe::Ok(problems)
    }
}

/// # Safety
/// `device` must come from `list`.
unsafe fn device_text(list: &DeviceList, device: &SP_DEVINFO_DATA, property: SETUP_DI_REGISTRY_PROPERTY) -> Option<String> {
    let mut buffer = [0u8; 512];
    // SAFETY: guaranteed by the caller; the slice carries its length.
    unsafe { SetupDiGetDeviceRegistryPropertyW(list.0, device, property, None, Some(&mut buffer), None) }.ok()?;
    let units: Vec<u16> = buffer.as_chunks().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
    Some(from_wide(&units)).filter(|t| !t.is_empty())
}

pub fn displays() -> Probe<Vec<Display>> {
    // SAFETY: both arrays are allocated with the counts that Windows asked
    // for, and request packets carry their type and size.
    unsafe {
        let (mut path_count, mut mode_count) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count) != ERROR_SUCCESS {
            return Probe::Unsupported("no screen is attached to this session".into());
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        let status =
            QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut path_count, paths.as_mut_ptr(), &mut mode_count, modes.as_mut_ptr(), None);
        if status != ERROR_SUCCESS {
            return Probe::Unsupported("no screen is attached to this session".into());
        }
        paths.truncate(path_count as usize);
        Probe::Ok(paths.iter().enumerate().filter_map(|(i, path)| display(i, path)).collect())
    }
}

/// # Safety
/// `path` must come from `QueryDisplayConfig`.
unsafe fn display(index: usize, path: &DISPLAYCONFIG_PATH_INFO) -> Option<Display> {
    let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
    source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
    source.header.size = size_of_val(&source) as u32;
    source.header.adapterId = path.sourceInfo.adapterId;
    source.header.id = path.sourceInfo.id;
    let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
    target.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
    target.header.size = size_of_val(&target) as u32;
    target.header.adapterId = path.targetInfo.adapterId;
    target.header.id = path.targetInfo.id;
    // SAFETY: each packet is complete, and larger than its header.
    unsafe {
        if DisplayConfigGetDeviceInfo(&mut source.header) != 0 {
            return None;
        }
        DisplayConfigGetDeviceInfo(&mut target.header);
        let device = PCWSTR(source.viewGdiDeviceName.as_ptr());
        let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
        if !EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut mode).as_bool() {
            return None;
        }
        let (width, height, refresh_hz) = (mode.dmPelsWidth, mode.dmPelsHeight, mode.dmDisplayFrequency);
        let mut max_refresh_hz = refresh_hz;
        for number in 0.. {
            if !EnumDisplaySettingsW(device, ENUM_DISPLAY_SETTINGS_MODE(number), &mut mode).as_bool() {
                break;
            }
            if (mode.dmPelsWidth, mode.dmPelsHeight) == (width, height) {
                max_refresh_hz = max_refresh_hz.max(mode.dmDisplayFrequency);
            }
        }
        let name = from_wide(&target.monitorFriendlyDeviceName);
        Some(Display {
            name: if name.is_empty() { format!("Display {}", index + 1) } else { name },
            width,
            height,
            refresh_hz,
            max_refresh_hz,
        })
    }
}

pub fn battery() -> Probe<Option<Battery>> {
    const NO_BATTERY: u8 = 128;
    const UNKNOWN: u8 = 255;
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: a plain output structure.
    if let Err(error) = unsafe { GetSystemPowerStatus(&mut status) } {
        return failed(error, "the battery");
    }
    if status.BatteryFlag == UNKNOWN || status.BatteryFlag & NO_BATTERY != 0 {
        return Probe::Ok(None);
    }
    let mut battery = Battery {
        charge_percent: (status.BatteryLifePercent <= 100).then_some(status.BatteryLifePercent),
        on_mains: status.ACLineStatus == 1,
        ..Default::default()
    };
    match battery_wear() {
        Ok(Some(info)) => {
            battery.design_mwh = info.DesignedCapacity;
            battery.full_mwh = info.FullChargedCapacity;
            battery.cycles = Some(info.CycleCount).filter(|c| *c > 0);
        }
        Ok(None) => {}
        Err(error) => return failed(error, "the battery"),
    }
    Probe::Ok(Some(battery))
}

fn battery_wear() -> windows::core::Result<Option<BATTERY_INFORMATION>> {
    // SAFETY: structures carry their sizes, and the detail buffer is as large
    // as the size that is passed with it.
    unsafe {
        let list =
            DeviceList(SetupDiGetClassDevsW(Some(&GUID_DEVCLASS_BATTERY), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE)?);
        let mut interface = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
        match SetupDiEnumDeviceInterfaces(list.0, None, &GUID_DEVCLASS_BATTERY, 0, &mut interface) {
            Err(error) if error.code() == ERROR_NO_MORE_ITEMS.to_hresult() => return Ok(None),
            other => other?,
        }
        let mut buffer = [0u64; 128];
        let detail = buffer.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        SetupDiGetDeviceInterfaceDetailW(list.0, &interface, Some(detail), size_of_val(&buffer) as u32, None, None)?;
        let device = Handle(CreateFileW(
            PCWSTR((&raw const (*detail).DevicePath).cast()),
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )?);
        let mut tag = [0u8; 4];
        device_io(&device, IOCTL_BATTERY_QUERY_TAG, &0u32.to_le_bytes(), &mut tag)?;
        let question = BATTERY_QUERY_INFORMATION { BatteryTag: u32::from_le_bytes(tag), InformationLevel: BatteryInformation, AtRate: 0 };
        let mut answer = [0u8; size_of::<BATTERY_INFORMATION>()];
        device_io(&device, IOCTL_BATTERY_QUERY_INFORMATION, as_bytes(&question), &mut answer)?;
        Ok(read_struct(&answer))
    }
}
