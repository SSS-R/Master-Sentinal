//! Which findings deserve a notification while the window is closed.

use sentinal_core::model::Unix;
use sentinal_core::rules::{Diagnosis, Finding, Severity};
use std::collections::HashMap;

/// A problem that comes and goes warns again only after this long a break.
const QUIET_SECS: i64 = 30 * 60;

#[derive(Default)]
pub struct Alerts(HashMap<String, Unix>);

impl Alerts {
    /// Remembers the problems in `diagnosis` and returns the new ones.
    pub fn update<'a>(&mut self, diagnosis: &'a Diagnosis, now: Unix) -> Vec<&'a Finding> {
        let new = |finding: &&Finding| {
            // Counts change when old events drop out of the 30 days, which is
            // not news.
            let key: String = finding.title.chars().filter(|c| !c.is_ascii_digit()).collect();
            self.0.insert(key, now).is_none_or(|last| now - last > QUIET_SECS)
        };
        diagnosis.findings.iter().filter(|f| f.severity >= Severity::Warning).filter(new).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sentinal_core::rules::Area;

    fn with(title: &str) -> Diagnosis {
        let finding = Finding {
            severity: Severity::Warning,
            area: Area::Live,
            title: title.into(),
            detail: String::new(),
            action: String::new(),
            evidence: Vec::new(),
        };
        Diagnosis { findings: vec![finding], ..Default::default() }
    }

    #[test]
    fn a_lasting_or_flapping_problem_warns_once() {
        let mut alerts = Alerts::default();
        assert_eq!(alerts.update(&with("GPU is hot"), 0).len(), 1);
        assert_eq!(alerts.update(&with("GPU is hot"), 60).len(), 0);
        assert_eq!(alerts.update(&with("GPU is hot"), 60 + QUIET_SECS).len(), 0);
        assert_eq!(alerts.update(&with("GPU is hot"), 62 + 2 * QUIET_SECS).len(), 1);
    }

    #[test]
    fn a_smaller_count_is_not_news() {
        let mut alerts = Alerts::default();
        alerts.update(&with("3 blue screens"), 0);
        assert!(alerts.update(&with("2 blue screens"), 5).is_empty());
    }
}
