//! The result of trying to read something.
//!
//! A diagnostics tool that turns "could not read" into "fine" is worse than no
//! tool. Every deep check therefore returns a [`Probe`], and the UI, reports
//! and rules all have to say which case they are in.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", content = "value", rename_all = "snake_case")]
pub enum Probe<T> {
    /// Not collected yet.
    #[default]
    Pending,
    Ok(T),
    /// Windows only answers this for an administrator.
    NeedsAdmin(String),
    /// This PC or this Windows edition does not provide it.
    Unsupported(String),
    /// It should have worked and did not.
    Failed(String),
}

impl<T> Probe<T> {
    pub fn ok(&self) -> Option<&T> {
        match self {
            Probe::Ok(value) => Some(value),
            _ => None,
        }
    }

    pub fn is_ok(&self) -> bool {
        matches!(self, Probe::Ok(_))
    }

    pub fn is_pending(&self) -> bool {
        matches!(self, Probe::Pending)
    }

    /// Why there is no value, in words for the user. `None` when there is one.
    pub fn reason(&self) -> Option<String> {
        match self {
            Probe::Ok(_) => None,
            Probe::Pending => Some("Still checking".into()),
            Probe::NeedsAdmin(what) => Some(format!("Needs administrator rights: {what}")),
            Probe::Unsupported(why) => Some(format!("Not available on this PC: {why}")),
            Probe::Failed(why) => Some(format!("Could not be read: {why}")),
        }
    }

    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Probe<U> {
        match self {
            Probe::Pending => Probe::Pending,
            Probe::Ok(value) => Probe::Ok(f(value)),
            Probe::NeedsAdmin(s) => Probe::NeedsAdmin(s),
            Probe::Unsupported(s) => Probe::Unsupported(s),
            Probe::Failed(s) => Probe::Failed(s),
        }
    }
}

impl<T, E: std::fmt::Display> From<Result<T, E>> for Probe<T> {
    fn from(result: Result<T, E>) -> Self {
        match result {
            Ok(value) => Probe::Ok(value),
            Err(error) => Probe::Failed(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unread_value_always_has_a_reason() {
        let cases: [Probe<u8>; 4] = [
            Probe::Pending,
            Probe::NeedsAdmin("SMART data".into()),
            Probe::Unsupported("no battery".into()),
            Probe::Failed("error 5".into()),
        ];
        for case in cases {
            assert!(case.ok().is_none());
            assert!(!case.reason().unwrap().is_empty());
        }
        assert_eq!(Probe::Ok(1).reason(), None);
    }

    #[test]
    fn json_names_the_status() {
        let json = serde_json::to_string(&Probe::<u8>::NeedsAdmin("x".into())).unwrap();
        assert_eq!(json, r#"{"status":"needs_admin","value":"x"}"#);
        let back: Probe<u8> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, Probe::NeedsAdmin("x".into()));
    }
}
