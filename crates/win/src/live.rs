//! The cheap numbers, read every couple of seconds.

use crate::common::{from_wide, wide};
use crate::gpu::Gpus;
use sentinal_core::fmt;
use sentinal_core::model::*;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::time::Instant;
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS};
use windows::Win32::Foundation::UNICODE_STRING;
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
use windows::Win32::System::SystemInformation::{GetTickCount64, GetWindowsDirectoryW, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::WindowsProgramming::SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION;
use windows::core::PCWSTR;

const TOP: usize = 8;
const MINUTE_SECS: u64 = 60;
/// Free space changes slowly, and asking wakes sleeping drives.
const VOLUME_REFRESH_SECS: u64 = 30;

pub struct LiveReader {
    gpus: Gpus,
    cores: Vec<CoreTimes>,
    processes: HashMap<usize, i64>,
    net: Option<(Instant, u64, u64)>,
    last: Instant,
    recent_cpu: VecDeque<(Instant, f32)>,
    volumes: Option<(Instant, Vec<Volume>)>,
}

#[derive(Clone, Copy, Default)]
struct CoreTimes {
    idle: i64,
    total: i64,
}

impl LiveReader {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            gpus: Gpus::find(),
            cores: core_times(),
            processes: processes().into_iter().map(|p| (p.id, p.cpu_time)).collect(),
            net: net_counters().map(|(down, up)| (Instant::now(), down, up)),
            last: Instant::now(),
            recent_cpu: VecDeque::new(),
            volumes: None,
        }
    }

    /// Loads are averages since the previous call.
    pub fn read(&mut self) -> Live {
        let elapsed_100ns = self.last.elapsed().as_nanos() as f64 / 100.0;
        self.last = Instant::now();
        let cpu = self.cpu();
        let (top_cpu, top_memory, process_count, own_memory) = self.top_processes(elapsed_100ns, cpu.per_core.len().max(1));
        Live {
            at: fmt::now(),
            cpu,
            memory: memory(),
            gpus: self.gpus.read(),
            volumes: self.volumes(),
            net: self.net_rate(),
            top_cpu,
            top_memory,
            process_count,
            own_memory,
            // SAFETY: no arguments.
            uptime_secs: unsafe { GetTickCount64() } / 1000,
        }
    }

    fn cpu(&mut self) -> CpuLoad {
        let now = core_times();
        let per_core: Vec<f32> = now
            .iter()
            .zip(&self.cores)
            .map(|(now, before)| {
                let (total, idle) = (now.total - before.total, now.idle - before.idle);
                if total <= 0 { 0.0 } else { ((total - idle) as f64 / total as f64 * 100.0).clamp(0.0, 100.0) as f32 }
            })
            .collect();
        self.cores = now;
        let total = if per_core.is_empty() { 0.0 } else { per_core.iter().sum::<f32>() / per_core.len() as f32 };

        self.recent_cpu.push_back((self.last, total));
        while self.recent_cpu.front().is_some_and(|(at, _)| at.elapsed().as_secs() > MINUTE_SECS) {
            self.recent_cpu.pop_front();
        }
        let covers_a_minute = self.recent_cpu.front().is_some_and(|(at, _)| at.elapsed().as_secs() + 5 >= MINUTE_SECS);
        let minute_average =
            covers_a_minute.then(|| self.recent_cpu.iter().map(|(_, load)| load).sum::<f32>() / self.recent_cpu.len() as f32);
        CpuLoad { total, minute_average, per_core }
    }

    fn top_processes(&mut self, elapsed_100ns: f64, cores: usize) -> (Vec<ProcessUsage>, Vec<ProcessUsage>, u32, u64) {
        const IDLE_PROCESS: usize = 0;
        let list = processes();
        let mut by_name: HashMap<&str, ProcessUsage> = HashMap::new();
        for p in list.iter().filter(|p| p.id != IDLE_PROCESS) {
            // A process that was not there before has no previous time.
            let before = self.processes.get(&p.id).copied().unwrap_or(p.cpu_time);
            let entry = by_name.entry(&p.name).or_insert_with(|| ProcessUsage { name: p.name.clone(), ..Default::default() });
            entry.count += 1;
            entry.memory += p.memory;
            if elapsed_100ns > 0.0 {
                entry.cpu += ((p.cpu_time - before).max(0) as f64 / elapsed_100ns / cores as f64 * 100.0) as f32;
            }
        }
        let mut top_cpu: Vec<_> = by_name.into_values().collect();
        let mut top_memory = top_cpu.clone();
        top_cpu.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
        top_cpu.truncate(TOP);
        top_cpu.retain(|p| p.cpu >= 0.1);
        top_memory.sort_by_key(|p| std::cmp::Reverse(p.memory));
        top_memory.truncate(TOP);
        self.processes = list.iter().map(|p| (p.id, p.cpu_time)).collect();
        let own = list.iter().find(|p| p.id == std::process::id() as usize).map_or(0, |p| p.memory);
        (top_cpu, top_memory, list.len() as u32, own)
    }

    fn net_rate(&mut self) -> NetRate {
        let Some((down, up)) = net_counters() else { return NetRate::default() };
        let previous = self.net.replace((Instant::now(), down, up));
        let Some((at, was_down, was_up)) = previous else { return NetRate::default() };
        let seconds = at.elapsed().as_secs_f64();
        if seconds <= 0.0 {
            return NetRate::default();
        }
        // Counters restart when an adapter reconnects.
        NetRate { down: down.saturating_sub(was_down) as f64 / seconds, up: up.saturating_sub(was_up) as f64 / seconds }
    }

    fn volumes(&mut self) -> Vec<Volume> {
        match &self.volumes {
            Some((at, volumes)) if at.elapsed().as_secs() < VOLUME_REFRESH_SECS => volumes.clone(),
            _ => {
                let volumes = volumes();
                self.volumes = Some((Instant::now(), volumes.clone()));
                volumes
            }
        }
    }
}

fn core_times() -> Vec<CoreTimes> {
    const PROCESSOR_PERFORMANCE: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(8);
    const MOST_CORES: usize = 256;
    let mut buffer = vec![SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION::default(); MOST_CORES];
    let mut used = 0;
    // SAFETY: the buffer is valid for the size passed with it.
    let status =
        unsafe { NtQuerySystemInformation(PROCESSOR_PERFORMANCE, buffer.as_mut_ptr().cast(), size_of_val(&buffer[..]) as u32, &mut used) };
    if status.is_err() {
        return Vec::new();
    }
    buffer.truncate(used as usize / size_of::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>());
    // Kernel time includes idle time.
    buffer.iter().map(|c| CoreTimes { idle: c.IdleTime, total: c.KernelTime + c.UserTime }).collect()
}

struct Process {
    id: usize,
    name: String,
    cpu_time: i64,
    memory: u64,
}

/// The start of SYSTEM_PROCESS_INFORMATION. Windows' headers hide most of
/// these fields, but Task Manager and every process viewer rely on them.
#[repr(C)]
struct ProcessRecord {
    next: u32,
    threads: u32,
    private_working_set: i64,
    hard_faults: u32,
    threads_high: u32,
    cycles: u64,
    created: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UNICODE_STRING,
    base_priority: i32,
    id: usize,
}

fn processes() -> Vec<Process> {
    const PROCESS_INFORMATION: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(5);
    let mut buffer: Vec<u64> = vec![0; 64 * 1024];
    let mut needed = 0u32;
    // The list can grow between two calls, so allow a few tries.
    for _ in 0..5 {
        let size = size_of_val(&buffer[..]) as u32;
        // SAFETY: the buffer is valid for `size` bytes and aligned to 8.
        let status = unsafe { NtQuerySystemInformation(PROCESS_INFORMATION, buffer.as_mut_ptr().cast::<c_void>(), size, &mut needed) };
        if status.is_ok() {
            return parse_processes(&buffer);
        }
        if needed <= size {
            break;
        }
        buffer = vec![0; needed as usize / 8 + 8 * 1024];
    }
    Vec::new()
}

fn parse_processes(buffer: &[u64]) -> Vec<Process> {
    let (start, length) = (buffer.as_ptr().cast::<u8>(), size_of_val(buffer));
    let mut list = Vec::with_capacity(256);
    let mut at = 0;
    while at + size_of::<ProcessRecord>() <= length {
        // SAFETY: the bounds are checked above, and Windows aligns records.
        let record = unsafe { &*start.add(at).cast::<ProcessRecord>() };
        let name = record.image_name;
        let name = if name.Buffer.is_null() {
            "System".to_owned()
        } else {
            // SAFETY: Windows points the name into the same buffer, and
            // `Length` counts bytes.
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(name.Buffer.0, name.Length as usize / 2) })
        };
        list.push(Process {
            id: record.id,
            name,
            cpu_time: record.user_time + record.kernel_time,
            memory: record.private_working_set.max(0) as u64,
        });
        if record.next == 0 {
            break;
        }
        at += record.next as usize;
    }
    list
}

fn memory() -> Memory {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: `dwLength` is set as the call requires.
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() {
        return Memory::default();
    }
    Memory {
        total: status.ullTotalPhys,
        available: status.ullAvailPhys,
        commit_used: status.ullTotalPageFile.saturating_sub(status.ullAvailPageFile),
        commit_limit: status.ullTotalPageFile,
    }
}

/// Bytes received and sent by physical adapters since they connected.
fn net_counters() -> Option<(u64, u64)> {
    /// Bits of `InterfaceAndOperStatusFlags`.
    const HARDWARE: u8 = 1;
    const FILTER: u8 = 2;
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: on success Windows hands over a table with `NumEntries` rows,
    // which is freed once below.
    unsafe {
        GetIfTable2(&mut table).ok().ok()?;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let sum = rows
            .iter()
            .filter(|r| {
                let flags = r.InterfaceAndOperStatusFlags._bitfield;
                r.OperStatus == IfOperStatusUp && flags & HARDWARE != 0 && flags & FILTER == 0
            })
            .fold((0, 0), |(down, up), r| (down + r.InOctets, up + r.OutOctets));
        FreeMibTable(table.cast());
        Some(sum)
    }
}

fn volumes() -> Vec<Volume> {
    let system = system_volume();
    // SAFETY: no arguments.
    let present = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|bit| present & (1 << bit) != 0).filter_map(|bit| volume(char::from(b'A' + bit), &system)).collect()
}

fn volume(letter: char, system: &str) -> Option<Volume> {
    let mount = format!("{letter}:");
    let root = wide(&format!("{letter}:\\"));
    let root = PCWSTR(root.as_ptr());
    // SAFETY: the path is NUL-terminated.
    let kind = match unsafe { GetDriveTypeW(root) } {
        2 => VolumeKind::Removable,
        3 => VolumeKind::Fixed,
        // A network drive that is offline can block for half a minute, and an
        // empty optical drive has nothing to say.
        _ => return None,
    };
    let (mut total, mut free) = (0, 0);
    let (mut label, mut file_system) = ([0u16; 64], [0u16; 32]);
    // SAFETY: every output pointer is valid; slices carry their lengths.
    unsafe {
        GetDiskFreeSpaceExW(root, None, Some(&mut total), Some(&mut free)).ok()?;
        let _ = GetVolumeInformationW(root, Some(&mut label), None, None, None, Some(&mut file_system));
    }
    Some(Volume { is_system: mount == system, mount, label: from_wide(&label), file_system: from_wide(&file_system), total, free, kind })
}

fn system_volume() -> String {
    let mut path = [0u16; 260];
    // SAFETY: the slice carries its length.
    unsafe { GetWindowsDirectoryW(Some(&mut path)) };
    from_wide(&path).chars().take(2).collect::<String>().to_uppercase()
}
