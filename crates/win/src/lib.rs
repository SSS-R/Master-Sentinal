//! Reads the PC. Every collector returns the plain types of `sentinal-core`.
#![cfg(windows)]

mod common;
mod drives;
mod events;
mod gpu;
mod hardware;
mod live;
mod network;
mod security;
mod startup;
mod store;
mod system;
mod toolrunner;
mod tray;
mod updates;

pub use live::LiveReader;
pub use network::{SpeedTest, speed_test, test_connection};
pub use store::{Store, inventory};
pub use system::{
    BACKGROUND, SingleInstance, bring_to_front, fit_to_screen, identity, in_full_screen, is_elevated, open, restart_elevated,
    reveal_in_explorer, save_dialog, show_crashes, start_at_sign_in, starts_at_sign_in,
};
pub use toolrunner::{Running, run_tool};
pub use tray::{Tray, TrayEvent};

use sentinal_core::model::Deep;
use std::sync::mpsc;
use std::time::{Duration, Instant};

type Apply = Box<dyn FnOnce(&mut Deep) + Send>;

/// Long enough for a slow hard drive, short enough that nobody gives up.
const DEADLINE: Duration = Duration::from_secs(60);

/// Runs all deep checks side by side and calls `progress` after each one.
///
/// Each check has a thread of its own, so one that hangs inside Windows costs
/// its own result and nothing else.
pub fn collect_deep(mut progress: impl FnMut(&Deep)) -> Deep {
    const CHECKS: [fn() -> Apply; 9] = [
        || {
            let v = hardware::hardware();
            Box::new(|d| d.hardware = v)
        },
        || {
            let v = (hardware::windows_info(), hardware::device_problems(), hardware::displays(), hardware::battery());
            Box::new(|d| (d.windows, d.devices, d.displays, d.battery) = v)
        },
        || {
            let v = drives::drives();
            Box::new(|d| d.drives = v)
        },
        || {
            let v = events::crashes();
            Box::new(|d| (d.crashes, d.memory_test) = v)
        },
        || {
            let v = events::boot();
            Box::new(|d| d.startup.boot = v)
        },
        || {
            let v = network::network();
            Box::new(|d| d.network = v)
        },
        || {
            let v = security::security();
            Box::new(|d| d.security = v)
        },
        || {
            let v = (startup::items(), startup::failed_services());
            Box::new(|d| (d.startup.items, d.startup.services) = v)
        },
        || {
            let v = updates::updates();
            Box::new(|d| d.updates = v)
        },
    ];
    let (sender, results) = mpsc::channel();
    for check in CHECKS {
        let sender = sender.clone();
        std::thread::spawn(move || {
            let _com = common::Com::start();
            // The receiver is gone if the deadline has passed.
            let _ = sender.send(check());
        });
    }
    drop(sender);

    let mut deep = Deep::default();
    let end = Instant::now() + DEADLINE;
    while let Ok(apply) = results.recv_timeout(end.saturating_duration_since(Instant::now())) {
        apply(&mut deep);
        progress(&deep);
    }
    deep.give_up("Windows did not answer in time");
    deep
}
