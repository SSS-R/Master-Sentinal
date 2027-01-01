//! Graphics cards of any maker, through the interface Task Manager uses.

use crate::common::from_wide;
use sentinal_core::model::{GpuLoad, percent};
use std::mem::zeroed;
use std::time::Instant;
use windows::Wdk::Graphics::Direct3D::*;
use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Direct3D10::ID3D10Device;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIFactory1};
use windows::core::Interface;

struct Gpu {
    name: String,
    driver: String,
    memory_total: u64,
    luid: LUID,
    adapter: u32,
    engines: u32,
    segments: u32,
    /// Running time of each engine at the previous reading, in 100 ns.
    last_running: Vec<i64>,
    last_read: Instant,
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by `open` and is closed once.
        let _ = unsafe { D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: self.adapter }) };
    }
}

pub struct Gpus(Vec<Gpu>);

impl Gpus {
    pub fn find() -> Self {
        // SAFETY: plain COM calls on interfaces that this function owns.
        let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return Gpus(Vec::new()) };
        let mut found: Vec<Gpu> = Vec::new();
        for index in 0.. {
            // SAFETY: as above.
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else { break };
            if let Some(gpu) = open(&adapter, false) {
                // One card can be listed again for a second output driver.
                if !found.iter().any(|g| g.luid == gpu.luid) {
                    found.push(gpu);
                }
            }
        }
        Gpus(found)
    }

    pub fn read(&mut self) -> Vec<GpuLoad> {
        self.0.iter_mut().map(Gpu::read).collect()
    }
}

fn open(adapter: &IDXGIAdapter1, even_software: bool) -> Option<Gpu> {
    // SAFETY: the interface is valid, and every structure passed to the kernel
    // is initialised and outlives its call.
    unsafe {
        let info = adapter.GetDesc1().ok()?;
        // On a PC without a graphics card, Windows lists its software renderer
        // without that flag.
        let is_software = info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 || (info.VendorId, info.DeviceId) == (0x1414, 0x8c);
        if is_software && !even_software {
            return None;
        }
        let mut request = D3DKMT_OPENADAPTERFROMLUID { AdapterLuid: info.AdapterLuid, ..Default::default() };
        D3DKMTOpenAdapterFromLuid(&mut request).ok().ok()?;
        let mut gpu = Gpu {
            name: from_wide(&info.Description),
            driver: adapter.CheckInterfaceSupport(&ID3D10Device::IID).map(driver_version).unwrap_or_default(),
            memory_total: info.DedicatedVideoMemory as u64,
            luid: info.AdapterLuid,
            adapter: request.hAdapter,
            engines: 0,
            segments: 0,
            last_running: Vec::new(),
            last_read: Instant::now(),
        };
        if let Some(result) = gpu.statistics(D3DKMT_QUERYSTATISTICS_ADAPTER, 0) {
            gpu.engines = result.AdapterInformation.NodeCount.min(64);
            gpu.segments = result.AdapterInformation.NbSegments.min(64);
        }
        gpu.last_running = gpu.running_times();
        Some(gpu)
    }
}

fn driver_version(packed: i64) -> String {
    let part = |shift: u32| (packed >> shift) & 0xffff;
    format!("{}.{}.{}.{}", part(48), part(32), part(16), part(0))
}

impl Gpu {
    /// `item` is the engine or memory segment, for the requests that have one.
    fn statistics(&self, kind: D3DKMT_QUERYSTATISTICS_TYPE, item: u32) -> Option<D3DKMT_QUERYSTATISTICS_RESULT> {
        // SAFETY: the structure is plain data. The kernel writes its answer
        // into it, although the binding declares the pointer as read-only, so
        // the call gets a pointer that allows writing.
        unsafe {
            let mut query: D3DKMT_QUERYSTATISTICS = zeroed();
            query.Type = kind;
            query.AdapterLuid = self.luid;
            if kind == D3DKMT_QUERYSTATISTICS_NODE {
                query.Anonymous.QueryNode.NodeId = item;
            } else if kind == D3DKMT_QUERYSTATISTICS_SEGMENT {
                query.Anonymous.QuerySegment.SegmentId = item;
            }
            let query = &raw mut query;
            D3DKMTQueryStatistics(query).is_ok().then(|| (*query).QueryResult)
        }
    }

    fn running_times(&self) -> Vec<i64> {
        let running = |engine| {
            let result = self.statistics(D3DKMT_QUERYSTATISTICS_NODE, engine)?;
            // SAFETY: a node query fills the node member of the union.
            Some(unsafe { result.NodeInformation.GlobalInformation.RunningTime })
        };
        (0..self.engines).map(|engine| running(engine).unwrap_or(0)).collect()
    }

    fn read(&mut self) -> GpuLoad {
        let running = self.running_times();
        let elapsed = self.last_read.elapsed().as_nanos() as f64 / 100.0;
        self.last_read = Instant::now();
        // Like Task Manager: the busiest engine speaks for the whole card.
        let busiest = running.iter().zip(&self.last_running).map(|(now, before)| (now - before).max(0)).max();
        self.last_running = running;

        let mut in_use = 0;
        for segment in 0..self.segments {
            let Some(result) = self.statistics(D3DKMT_QUERYSTATISTICS_SEGMENT, segment) else { continue };
            // SAFETY: a segment query fills the segment member of the union.
            let info = unsafe { result.SegmentInformation };
            // Aperture segments are ordinary RAM lent to the card.
            if info.Aperture == 0 {
                in_use += info.BytesResident;
            }
        }
        // Processors with built-in graphics set aside a token amount.
        let has_own_memory = self.memory_total >= 512 << 20;
        GpuLoad {
            name: self.name.clone(),
            driver: self.driver.clone(),
            load: busiest.filter(|_| elapsed > 0.0).map(|b| (b as f64 / elapsed * 100.0).min(100.0) as f32),
            memory_used: (has_own_memory && self.segments > 0 && percent(in_use, self.memory_total) <= 101.0).then_some(in_use),
            memory_total: has_own_memory.then_some(self.memory_total),
            temperature_c: self.temperature(),
        }
    }

    fn temperature(&self) -> Option<f32> {
        // SAFETY: the kernel writes at most the given size into `data`.
        unsafe {
            let mut data: D3DKMT_ADAPTER_PERFDATA = zeroed();
            let mut query = D3DKMT_QUERYADAPTERINFO {
                hAdapter: self.adapter,
                Type: KMTQAITYPE_ADAPTERPERFDATA,
                pPrivateDriverData: (&raw mut data).cast(),
                PrivateDriverDataSize: size_of_val(&data) as u32,
            };
            D3DKMTQueryAdapterInfo(&mut query).ok().ok()?;
            // Tenths of a degree. Drivers that do not know answer zero.
            (data.Temperature > 0).then(|| data.Temperature as f32 / 10.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build machines have no graphics card, but Windows' software renderer
    /// answers the same questions.
    #[test]
    fn reads_an_adapter() {
        // SAFETY: as in `Gpus::find`.
        let adapter = unsafe { CreateDXGIFactory1::<IDXGIFactory1>().unwrap().EnumAdapters1(0) }.unwrap();
        let mut gpu = open(&adapter, true).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let load = gpu.read();
        eprintln!("{} engines, {} segments, {load:?}", gpu.engines, gpu.segments);
        assert!(!load.name.is_empty());
        assert!(load.load.is_some_and(|l| (0.0..=100.0).contains(&l)), "{load:?}");
    }
}
