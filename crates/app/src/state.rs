//! What the app knows right now.

use sentinal_core::history::{Change, KEEP_SECS, Minute};
use sentinal_core::model::{Deep, Live, Snapshot, Unix};
use sentinal_core::rules::{self, Diagnosis, Growth};
use sentinal_core::settings::Settings;
use sentinal_core::tools::{Outcome, Tool};
use std::collections::VecDeque;

/// Readings kept for the small charts.
pub const RECENT: usize = 90;

#[derive(Default)]
pub struct State {
    pub snapshot: Snapshot,
    pub settings: Settings,
    pub diagnosis: Diagnosis,
    pub growth: Vec<Growth>,
    pub recent: VecDeque<Live>,
    pub minutes: Vec<Minute>,
    pub changes: Vec<Change>,
    pub scanning: bool,
    /// When the last complete scan ended.
    pub scanned_at: Option<Unix>,
    pub outcomes: Vec<(Tool, Outcome)>,
    /// The tool at work, and how far it is if it says so.
    pub running: Option<(Tool, Option<u8>)>,
}

impl State {
    pub fn add_live(&mut self, live: Live) {
        if self.recent.len() == RECENT {
            self.recent.pop_front();
        }
        self.recent.push_back(live.clone());
        self.snapshot.live = live;
    }

    pub fn add_minute(&mut self, minute: Minute) {
        self.minutes.retain(|m| minute.at - m.at < KEEP_SECS);
        self.minutes.push(minute);
    }

    /// Results so far. A repeated scan keeps the old ones on screen until it
    /// is complete.
    pub fn scan_progress(&mut self, deep: Deep) {
        if self.scanned_at.is_none() {
            self.snapshot.deep = deep;
        }
    }

    pub fn scan_done(&mut self, deep: Deep, growth: Vec<Growth>, changes: Vec<Change>, now: Unix) {
        self.snapshot.deep = deep;
        self.growth = growth;
        self.changes = changes;
        self.scanning = false;
        self.scanned_at = Some(now);
    }

    /// `true` when there is something else to show than before.
    pub fn diagnose(&mut self, now: Unix) -> bool {
        let diagnosis = rules::diagnose(&self.snapshot, &self.settings, &self.growth, now);
        let changed = diagnosis != self.diagnosis;
        self.diagnosis = diagnosis;
        changed
    }

    pub fn tool_done(&mut self, tool: Tool, outcome: Outcome) {
        self.outcomes.retain(|(t, _)| *t != tool);
        self.outcomes.push((tool, outcome));
        self.running = None;
    }
}
