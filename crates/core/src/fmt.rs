//! Numbers and times as people read them.

use crate::model::Unix;
use chrono::{DateTime, Local, Utc};

/// Binary units with the labels Windows uses.
pub fn bytes(value: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut size = value as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 || size >= 100.0 { format!("{size:.0} {}", UNITS[unit]) } else { format!("{size:.1} {}", UNITS[unit]) }
}

pub fn rate(bytes_per_second: f64) -> String {
    format!("{}/s", bytes(bytes_per_second.max(0.0) as u64))
}

/// Link speeds are quoted in decimal bits.
pub fn link_speed(bits_per_second: u64) -> String {
    match bits_per_second {
        0 => "unknown speed".into(),
        b if b >= 1_000_000_000 => format!("{} Gbps", trim(b as f64 / 1e9)),
        b => format!("{} Mbps", trim(b as f64 / 1e6)),
    }
}

fn trim(value: f64) -> String {
    let text = format!("{value:.1}");
    text.strip_suffix(".0").map(str::to_owned).unwrap_or(text)
}

pub fn duration(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60);
    if days > 0 {
        format!("{days} d {hours} h")
    } else if hours > 0 {
        format!("{hours} h {minutes} min")
    } else if minutes > 0 {
        format!("{minutes} min")
    } else {
        format!("{seconds} s")
    }
}

fn local(at: Unix) -> Option<DateTime<Local>> {
    DateTime::<Utc>::from_timestamp(at, 0).map(|t| t.with_timezone(&Local))
}

pub fn date_time(at: Unix) -> String {
    local(at).map(|t| t.format("%d %b %Y, %H:%M").to_string()).unwrap_or_default()
}

pub fn date(at: Unix) -> String {
    local(at).map(|t| t.format("%d %b %Y").to_string()).unwrap_or_default()
}

pub fn clock(at: Unix) -> String {
    local(at).map(|t| t.format("%H:%M").to_string()).unwrap_or_default()
}

pub fn ago(at: Unix, now: Unix) -> String {
    let seconds = (now - at).max(0);
    match seconds {
        0..=59 => "just now".into(),
        60..=3599 => plural(seconds / 60, "minute") + " ago",
        3600..=86_399 => plural(seconds / 3600, "hour") + " ago",
        _ => plural(seconds / 86_400, "day") + " ago",
    }
}

pub fn plural(count: i64, noun: &str) -> String {
    if count == 1 { format!("1 {noun}") } else { format!("{count} {noun}s") }
}

/// `a, b and c`
pub fn join(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

pub fn now() -> Unix {
    Utc::now().timestamp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(bytes(34_359_738_368), "32.0 GB");
        assert_eq!(bytes(500_107_862_016), "466 GB");
        assert_eq!(link_speed(2_500_000_000), "2.5 Gbps");
        assert_eq!(link_speed(1_000_000_000), "1 Gbps");
        assert_eq!(rate(-3.0), "0 B/s");
    }

    #[test]
    fn times() {
        assert_eq!(duration(59), "59 s");
        assert_eq!(duration(93_600), "1 d 2 h");
        assert_eq!(ago(100, 90), "just now");
        assert_eq!(ago(0, 3600), "1 hour ago");
        assert_eq!(ago(0, 200_000), "2 days ago");
    }

    #[test]
    fn lists_read_like_a_sentence() {
        let join = |items: &[&str]| join(&items.iter().map(|i| i.to_string()).collect::<Vec<_>>());
        assert_eq!((join(&["a"]).as_str(), join(&["a", "b"]).as_str(), join(&["a", "b", "c"]).as_str()), ("a", "a and b", "a, b and c"));
    }
}
