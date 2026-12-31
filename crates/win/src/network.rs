//! Network state, and the two tests that send traffic.
//!
//! [`network`] only asks Windows what it already knows. Nothing leaves the PC
//! until the user presses a button that calls [`test_connection`] or
//! [`speed_test`].

use crate::common::*;
use sentinal_core::brand;
use sentinal_core::model::{Adapter, Network};
use sentinal_core::probe::Probe;
use std::ffi::c_void;
use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::NetworkListManager::{INetworkListManager, NetworkListManager};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::{Error, PCWSTR, Result};

/// The public resolver the connection test talks to.
const TEST_ADDRESS: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);
const TEST_NAME: &str = "one.one.one.one";
const SPEED_HOST: &str = "speed.cloudflare.com";

pub fn network() -> Probe<Network> {
    let mut network = match adapters() {
        Ok(network) => network,
        Err(error) => return failed(error, "network adapters"),
    };
    // SAFETY: COM is started by the calling thread.
    let connected = unsafe {
        CoCreateInstance::<_, INetworkListManager>(&NetworkListManager, None, CLSCTX_ALL).and_then(|m| m.IsConnectedToInternet())
    };
    network.internet_works = connected.ok().map(|c| c.as_bool());
    Probe::Ok(network)
}

fn adapters() -> Result<Network> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    let mut size = 32 * 1024u32;
    let buffer = loop {
        let mut buffer = vec![0u64; size as usize / 8 + 1];
        // SAFETY: the buffer is valid for `size` bytes and aligned to 8.
        let status = unsafe { GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(buffer.as_mut_ptr().cast()), &mut size) };
        match WIN32_ERROR(status) {
            ERROR_SUCCESS => break buffer,
            ERROR_BUFFER_OVERFLOW => continue,
            error => return Err(Error::from(error)),
        }
    };
    let mut network = Network::default();
    let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    // SAFETY: Windows links the records, and everything they point to lies in
    // `buffer`, which lives until the end of this function.
    while let Some(adapter) = unsafe { next.as_ref() } {
        next = adapter.Next;
        if !matches!(adapter.IfType, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211 | IF_TYPE_WWANPP | IF_TYPE_WWANPP2) {
            continue;
        }
        // SAFETY: as above.
        unsafe {
            let up = adapter.OperStatus == IfOperStatusUp;
            network.adapters.push(Adapter {
                name: from_pointer(adapter.FriendlyName.0),
                description: from_pointer(adapter.Description.0),
                up,
                link_bps: if up && adapter.ReceiveLinkSpeed != u64::MAX { adapter.ReceiveLinkSpeed } else { 0 },
            });
            if up {
                let mut dns = adapter.FirstDnsServerAddress;
                while let Some(server) = dns.as_ref() {
                    add(&mut network.dns_servers, address(&server.Address));
                    dns = server.Next;
                }
                let mut gateway = adapter.FirstGatewayAddress;
                while let Some(entry) = gateway.as_ref() {
                    add(&mut network.gateways, address(&entry.Address));
                    gateway = entry.Next;
                }
            }
        }
    }
    // IPv4 first: that is the one the ping below can use.
    network.gateways.sort_by_key(|g| g.contains(':'));
    Ok(network)
}

fn add(list: &mut Vec<String>, address: Option<String>) {
    if let Some(address) = address.filter(|a| !list.contains(a)) {
        list.push(address);
    }
}

/// # Safety
/// `socket` must hold a valid address of the size it states.
unsafe fn address(socket: &SOCKET_ADDRESS) -> Option<String> {
    // SAFETY: guaranteed by the caller; the family says which layout applies.
    unsafe {
        let raw = socket.lpSockaddr.as_ref()?;
        match raw.sa_family {
            AF_INET => Some(Ipv4Addr::from((*socket.lpSockaddr.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr.to_ne_bytes()).to_string()),
            AF_INET6 => Some(std::net::Ipv6Addr::from((*socket.lpSockaddr.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte).to_string()),
            _ => None,
        }
    }
}

/// Pings the router, opens a connection to 1.1.1.1 and looks up one name.
/// Runs only when the user asks for it.
pub fn test_connection() -> Probe<Network> {
    let _com = Com::start();
    let mut probe = network();
    if let Probe::Ok(network) = &mut probe {
        network.gateway_ms = network.gateways.iter().find_map(|g| g.parse().ok()).and_then(ping);
        let start = Instant::now();
        let reached = TcpStream::connect_timeout(&SocketAddr::from((TEST_ADDRESS, 443)), Duration::from_secs(4)).is_ok();
        network.internet_ms = reached.then(|| start.elapsed().as_millis() as u32);
        network.internet_works = Some(reached);
        network.dns_works = Some((TEST_NAME, 443).to_socket_addrs().is_ok_and(|mut found| found.next().is_some()));
        network.tested = true;
    }
    probe
}

fn ping(address: Ipv4Addr) -> Option<u32> {
    const TIMEOUT_MS: u32 = 1500;
    let mut reply = [0u64; 32];
    // SAFETY: the reply buffer is larger than the documented minimum for an
    // empty request, and the handle is closed once.
    unsafe {
        let icmp = IcmpCreateFile().ok()?;
        let count = IcmpSendEcho(
            icmp,
            u32::from_ne_bytes(address.octets()),
            std::ptr::null(),
            0,
            None,
            reply.as_mut_ptr().cast(),
            size_of_val(&reply) as u32,
            TIMEOUT_MS,
        );
        let _ = IcmpCloseHandle(icmp);
        let answer = &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>();
        (count > 0 && answer.Status == IP_SUCCESS).then_some(answer.RoundTripTime)
    }
}

pub struct SpeedTest {
    pub down_mbps: f64,
    pub up_mbps: f64,
}

/// Downloads and uploads test data for up to eight seconds each way.
pub fn speed_test() -> std::result::Result<SpeedTest, String> {
    Ok(SpeedTest { down_mbps: measure_download()?, up_mbps: measure_upload().map_err(|error| describe(&error))? })
}

const LONGEST: Duration = Duration::from_secs(8);
const DOWNLOAD_BYTES: u32 = 50_000_000;
const UPLOAD_BYTES: u32 = 50_000_000;

/// A WinHTTP handle. `request` returns parents before children, and Rust drops
/// them in reverse.
struct Http(*mut c_void);

impl Drop for Http {
    fn drop(&mut self) {
        // SAFETY: owned and closed once.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn opened(handle: *mut c_void) -> Result<Http> {
    if handle.is_null() { Err(Error::from_thread()) } else { Ok(Http(handle)) }
}

fn request(verb: &str, path: &str) -> Result<(Http, Http, Http)> {
    let agent = wide(&format!("{}/{}", brand::DATA_DIR, brand::VERSION));
    let (host, verb, path) = (wide(SPEED_HOST), wide(verb), wide(path));
    // SAFETY: all strings are NUL-terminated and outlive the calls.
    unsafe {
        let session = opened(WinHttpOpen(PCWSTR(agent.as_ptr()), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 5_000, 5_000, 10_000, 10_000)?;
        let connection = opened(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), 443, 0))?;
        let request = opened(WinHttpOpenRequest(
            connection.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        Ok((session, connection, request))
    }
}

fn measure_download() -> std::result::Result<f64, String> {
    const OK: u32 = 200;
    let (_session, _connection, request) = request("GET", &format!("/__down?bytes={DOWNLOAD_BYTES}")).map_err(|error| describe(&error))?;
    let status = answer(&request).map_err(|error| describe(&error))?;
    if status != OK {
        return Err(format!("{SPEED_HOST} refused (HTTP {status}). Try again in a few minutes"));
    }
    read_all(&request).map_err(|error| describe(&error))
}

/// Sends the request and returns the status code of the answer.
fn answer(request: &Http) -> Result<u32> {
    let (mut status, mut size) = (0u32, size_of::<u32>() as u32);
    // SAFETY: the number is valid for the size passed with it.
    unsafe {
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            std::ptr::null_mut(),
        )?;
    }
    Ok(status)
}

fn read_all(request: &Http) -> Result<f64> {
    let mut buffer = vec![0u8; 256 * 1024];
    // SAFETY: the buffer is valid for the length passed with it.
    unsafe {
        let (start, mut total) = (Instant::now(), 0u64);
        while start.elapsed() < LONGEST {
            let mut read = 0;
            WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut read)?;
            if read == 0 {
                break;
            }
            total += read as u64;
        }
        mbps(total, start)
    }
}

fn measure_upload() -> Result<f64> {
    let (_session, _connection, request) = request("POST", "/__up")?;
    let chunk = vec![0u8; 256 * 1024];
    // SAFETY: the chunk is valid for the length passed with it.
    unsafe {
        WinHttpSendRequest(request.0, None, None, 0, UPLOAD_BYTES, 0)?;
        let (start, mut total) = (Instant::now(), 0u64);
        while start.elapsed() < LONGEST && total < UPLOAD_BYTES as u64 {
            let size = chunk.len().min(UPLOAD_BYTES as usize - total as usize) as u32;
            let mut written = 0;
            WinHttpWriteData(request.0, Some(chunk.as_ptr().cast()), size, &mut written)?;
            total += written as u64;
        }
        mbps(total, start)
    }
}

fn mbps(bytes: u64, start: Instant) -> Result<f64> {
    Ok(bytes as f64 * 8.0 / start.elapsed().as_secs_f64().max(0.001) / 1e6)
}
