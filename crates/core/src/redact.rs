//! Removes what identifies a person or a machine before a report is shared.

use crate::model::Snapshot;
use crate::rules::Diagnosis;
use serde_json::Value;

/// Who is using this PC. Collected locally, only to be taken out again.
#[derive(Clone, Debug, Default)]
pub struct Identity {
    pub user: String,
    pub computer: String,
}

/// Shorter names would blank out parts of ordinary words.
const SHORTEST_NAME: usize = 3;
/// These names say nothing about who it is, and stand inside ordinary words
/// such as "administrator".
const COMMON_NAMES: [&str; 6] = ["admin", "administrator", "owner", "system", "user", "windows"];

const SERIAL_FIELDS: [&str; 2] = ["serial", "board_serial"];

pub fn text(input: &str, identity: &Identity) -> String {
    let mut output = hide_profile_folders(input);
    for (name, placeholder) in [(&identity.computer, "[PC]"), (&identity.user, "[USER]")] {
        if name.chars().count() >= SHORTEST_NAME && !COMMON_NAMES.iter().any(|common| name.eq_ignore_ascii_case(common)) {
            output = replace_ignoring_case(&output, name, placeholder);
        }
    }
    output
}

/// `C:\Users\anyone\file` becomes `C:\Users\[USER]\file`, whoever it is.
fn hide_profile_folders(input: &str) -> String {
    const MARKER: &str = "\\users\\";
    let mut output = String::with_capacity(input.len());
    let mut rest = input;
    // ASCII lowercasing keeps byte positions the same.
    while let Some(at) = rest.to_ascii_lowercase().find(MARKER) {
        let (before, after) = rest.split_at(at + MARKER.len());
        output.push_str(before);
        let end = after.find(['\\', '"', '/']).unwrap_or(after.len());
        let folder = &after[..end];
        output.push_str(if folder.eq_ignore_ascii_case("public") || folder.is_empty() { folder } else { "[USER]" });
        rest = &after[end..];
    }
    output + rest
}

fn replace_ignoring_case(input: &str, name: &str, placeholder: &str) -> String {
    let (haystack, needle) = (input.to_ascii_lowercase(), name.to_ascii_lowercase());
    let mut output = String::with_capacity(input.len());
    let mut from = 0;
    while let Some(at) = haystack[from..].find(&needle) {
        output.push_str(&input[from..from + at]);
        output.push_str(placeholder);
        from += at + needle.len();
    }
    output + &input[from..]
}

/// A copy with names, profile folders and serial numbers taken out of every
/// field, including ones added later.
pub fn snapshot(original: &Snapshot, identity: &Identity) -> Snapshot {
    let mut value = serde_json::to_value(original).unwrap_or_default();
    walk(&mut value, identity);
    serde_json::from_value(value).unwrap_or_default()
}

/// The findings, with the same taken out of their texts.
pub fn diagnosis(original: &Diagnosis, identity: &Identity) -> Diagnosis {
    let mut copy = original.clone();
    let texts = copy.findings.iter_mut().flat_map(|f| [&mut f.title, &mut f.detail, &mut f.action].into_iter().chain(&mut f.evidence));
    for found in texts.chain(copy.unread.iter_mut().map(|(_, reason)| reason)) {
        *found = text(found, identity);
    }
    copy
}

fn walk(value: &mut Value, identity: &Identity) {
    match value {
        Value::String(s) => *s = text(s, identity),
        Value::Array(items) => items.iter_mut().for_each(|v| walk(v, identity)),
        Value::Object(fields) => {
            for (name, field) in fields {
                if SERIAL_FIELDS.contains(&name.as_str()) && field.is_string() {
                    *field = Value::String("[REMOVED]".into());
                } else {
                    walk(field, identity);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    use crate::probe::Probe;

    fn me() -> Identity {
        Identity { user: "kim".into(), computer: "KIMS-PC".into() }
    }

    #[test]
    fn names_and_profile_folders_go() {
        assert_eq!(text(r#""C:\Users\Kim\AppData\x.exe" on kims-pc"#, &me()), r#""C:\Users\[USER]\AppData\x.exe" on [PC]"#);
        assert_eq!(text(r"c:\users\Someone Else\a and D:\Users\Public\b", &me()), r"c:\users\[USER]\a and D:\Users\Public\b");
        assert_eq!(text("no names: Ünïcode", &me()), "no names: Ünïcode");
        let short = Identity { user: "al".into(), computer: String::new() };
        assert_eq!(text("signal", &short), "signal");
        let common = Identity { user: "Admin".into(), computer: String::new() };
        assert_eq!(text("Restart as administrator", &common), "Restart as administrator");
    }

    #[test]
    fn a_whole_snapshot_keeps_its_readings_and_loses_its_owner() {
        let original = Snapshot {
            deep: Deep {
                hardware: Probe::Ok(Hardware {
                    computer_name: "KIMS-PC".into(),
                    board_serial: "SN42".into(),
                    cores: 6,
                    ..Default::default()
                }),
                drives: Probe::Ok(vec![Drive { serial: "SN43".into(), model: "ACME".into(), ..Default::default() }]),
                startup: Startup {
                    items: Probe::Ok(vec![StartupItem { path: Some(r"C:\Users\kim\tool.exe".into()), ..Default::default() }]),
                    ..Default::default()
                },
                ..Default::default()
            },
            ..Default::default()
        };
        let clean = snapshot(&original, &me());
        assert_eq!(clean.deep.hardware.ok().unwrap().cores, 6);
        let json = serde_json::to_string(&clean).unwrap().to_lowercase();
        for secret in ["kims-pc", "kim", "sn42", "sn43"] {
            assert!(!json.contains(secret), "{secret}");
        }
        assert!(json.contains("acme"));
    }

    #[test]
    fn findings_lose_the_owner_too() {
        let mut found = crate::rules::Diagnosis::default();
        found.unread.push(("Startup apps".into(), r"C:\Users\kim\a.lnk on KIMS-PC".into()));
        assert_eq!(diagnosis(&found, &me()).unread[0].1, r"C:\Users\[USER]\a.lnk on [PC]");
    }
}
