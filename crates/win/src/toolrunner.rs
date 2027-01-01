//! Runs one of the fixed Windows tools and follows its output.

use crate::common::*;
use crate::system::{self, system_folder};
use sentinal_core::tools::{self, Outcome, Tool, Verdict};
use std::io::Read;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Com::CoCreateGuid;
use windows::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::core::PCWSTR;

/// A tool that may be running. Clone it to stop the tool from another thread.
#[derive(Clone, Default)]
pub struct Running(Arc<State>);

#[derive(Default)]
struct State {
    stopped: AtomicBool,
    job: Mutex<Option<Job>>,
}

/// Holds the tool and every helper it starts, so that all of them can be ended.
struct Job(Handle);

// SAFETY: a job handle may be used from any thread.
unsafe impl Send for Job {}

impl Running {
    pub fn stop(&self) {
        self.0.stopped.store(true, Ordering::SeqCst);
        if let Some(job) = &*self.0.job.lock().unwrap_or_else(|e| e.into_inner()) {
            // SAFETY: the handle is valid while the lock is held.
            let _ = unsafe { TerminateJobObject(job.0.0, 1) };
        }
    }
}

/// Runs `tool` and waits for it. `volume` matters to the disk check only.
pub fn run_tool(tool: Tool, volume: &str, running: &Running, mut progress: impl FnMut(u8)) -> Outcome {
    let fail = |summary: String| Outcome { verdict: Verdict::Failed, summary };
    let info = tool.info();
    let Some(report) = report_path() else { return fail("Windows gave no name for the report.".into()) };
    let mut arguments = Vec::new();
    for argument in info.arguments {
        arguments.push(match *argument {
            tools::REPORT_PATH => report.display().to_string(),
            tools::VOLUME => match tools::volume_argument(volume) {
                Some(volume) => volume,
                None => return fail("That is not a drive letter.".into()),
            },
            fixed => fixed.to_owned(),
        });
    }
    let folder = system_folder();
    let mut command = Command::new(folder.join(info.program));
    command.args(arguments).current_dir(&folder);
    if info.own_window {
        return match command.spawn() {
            Ok(_) => Outcome { verdict: Verdict::Good, summary: "Opened in its own window.".into() },
            Err(error) => fail(not_started(&error)),
        };
    }

    let started = command.creation_flags(CREATE_NO_WINDOW.0).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let mut child = match started {
        Ok(child) => child,
        Err(error) => return fail(not_started(&error)),
    };
    // SAFETY: both handles are valid; the job is new and unnamed.
    let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map(Handle);
    if let Ok(job) = job {
        // SAFETY: as above.
        if unsafe { AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle())) }.is_ok() {
            *running.0.job.lock().unwrap_or_else(|e| e.into_inner()) = Some(Job(job));
        }
    }

    // One thread reads the output; this one watches the clock.
    let (sender, chunks) = std::sync::mpsc::channel::<Vec<u8>>();
    if let Some(mut stdout) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            while let Ok(read @ 1..) = stdout.read(&mut chunk) {
                if sender.send(chunk[..read].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    let mut output = Vec::new();
    let end = Instant::now() + Duration::from_secs(info.timeout_minutes * 60);
    let mut timed_out = false;
    let status = loop {
        while let Ok(chunk) = chunks.recv_timeout(Duration::from_millis(200)) {
            output.extend(chunk);
            // The newest numbers are at the end; an even cut keeps UTF-16 whole.
            let tail = &output[output.len().saturating_sub(512) & !1..];
            if let Some(percent) = tools::progress(&tools::decode(tail)) {
                progress(percent);
            }
        }
        match child.try_wait() {
            Ok(None) if Instant::now() > end => {
                timed_out = true;
                running.stop();
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Ok(Some(status)) => break status,
            Err(error) => return fail(format!("Windows lost track of it: {error}")),
        }
    };
    running.0.job.lock().unwrap_or_else(|e| e.into_inner()).take();
    output.extend(chunks.try_iter().flatten());

    if timed_out {
        return fail(format!("It ran for more than {} minutes and was stopped.", info.timeout_minutes));
    }
    if running.0.stopped.load(Ordering::SeqCst) {
        return Outcome { verdict: Verdict::Stopped, summary: "Stopped before it finished.".into() };
    }
    let written = std::fs::read(&report).ok().map(|bytes| tools::decode(&bytes));
    let outcome = tools::interpret(tool, status.code().unwrap_or(-1) as u32, &tools::decode(&output), written.as_deref());
    if tool == Tool::BatteryReport && outcome.verdict == Verdict::Good {
        system::open(&report.display().to_string());
    } else {
        let _ = std::fs::remove_file(&report);
    }
    outcome
}

/// A name that nobody can guess, so nobody can put a trap there for a tool
/// that writes with administrator rights.
fn not_started(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "This Windows edition does not include this tool.".into(),
        _ => format!("Windows did not start it: {error}"),
    }
}

fn report_path() -> Option<PathBuf> {
    // SAFETY: no arguments.
    let id = unsafe { CoCreateGuid() }.ok()?;
    Some(std::env::temp_dir().join(format!("{:032x}.html", id.to_u128())))
}
