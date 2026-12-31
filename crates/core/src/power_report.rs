//! Reads the report that `powercfg /energy` writes.
//!
//! Windows prints a deliberate choice, such as a high-performance power plan,
//! as a red "Error". Shown raw, that frightens people about a healthy PC, so
//! this keeps the content and drops the alarm.

const MAX_LINES: usize = 6;

fn friendly(category: &str) -> Option<&'static str> {
    Some(match category {
        "USB Suspend" => "USB devices that do not use power saving. Very common and harmless.",
        "System Availability Requests" => "Apps that kept the PC awake during the check.",
        "Power Policy" => "The power plan favours speed over saving energy. Normal on desktops.",
        "CPU Utilization" => "The processor was busy during the check.",
        "Processor Power Management" => "Processor power saving is reduced.",
        "Platform Timer Resolution" => "Apps that asked for a high-resolution timer, which uses a little more power.",
        "Device Drivers" => "A driver that keeps the PC from saving more power.",
        "Battery" => "A note about the battery. Worth a look on a laptop.",
        _ => return None,
    })
}

pub struct PowerSummary {
    pub suggestions: usize,
    /// (text, how many entries it stands for)
    pub lines: Vec<(String, usize)>,
}

impl PowerSummary {
    pub fn headline(&self) -> String {
        match self.suggestions {
            0 => "No power-saving suggestions.".into(),
            n => format!("{} from Windows. These are tips for using less power, not faults.", crate::fmt::plural(n as i64, "suggestion")),
        }
    }
}

pub fn summarize(html: &str) -> PowerSummary {
    let mut lines: Vec<(String, usize)> = Vec::new();
    let mut suggestions = 0;
    for name in entry_names(html) {
        suggestions += 1;
        let (category, rest) = name.split_once(':').unwrap_or((&name, &name));
        let title = if rest.trim().is_empty() { category } else { rest };
        let text = friendly(category.trim()).unwrap_or(title.trim()).to_owned();
        match lines.iter_mut().find(|(known, _)| *known == text) {
            Some((_, count)) => *count += 1,
            None => lines.push((text, 1)),
        }
    }
    lines.truncate(MAX_LINES);
    PowerSummary { suggestions, lines }
}

/// Titles of the error and warning entries. The class attribute is written
/// with line breaks inside it: `class="\n  error-log-entry\n"`.
fn entry_names(html: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut wanted = false;
    for piece in html.split("<div").skip(1) {
        let Some((tag, body)) = piece.split_once('>') else { continue };
        if tag.contains("error-log-entry") || tag.contains("warning-log-entry") {
            wanted = true;
        } else if tag.contains("info-log-entry") {
            wanted = false;
        } else if wanted && tag.contains("log-entry-header") {
            let text = body.split("</div>").next().unwrap_or("");
            names.push(strip_tags(text));
            wanted = false;
        }
    }
    names
}

fn strip_tags(html: &str) -> String {
    let mut text = String::new();
    let mut inside = false;
    for c in html.chars() {
        match c {
            '<' => inside = true,
            '>' if inside => inside = false,
            c if !inside => text.push(c),
            _ => {}
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_entries_and_ignores_information() {
        let entry = |class: &str, title: &str| {
            format!("<div class=\"\n  {class}\n\"><div class=\"log-entry-header\">{title}</div><div>detail</div></div>")
        };
        let html = [
            entry("error-log-entry", "USB Suspend:USB Device not Entering Selective Suspend"),
            entry("error-log-entry", "USB Suspend:USB Device not Entering Selective Suspend"),
            entry("warning-log-entry", "Something New:A <b>fresh</b> tip"),
            entry("warning-log-entry", "No Detail:"),
            entry("info-log-entry", "Power Policy:Active Power Plan"),
        ]
        .concat();
        let summary = summarize(&html);
        assert_eq!(summary.suggestions, 4);
        assert_eq!(summary.lines[0].1, 2);
        assert_eq!(summary.lines[1], ("A fresh tip".to_string(), 1));
        assert_eq!(summary.lines[2].0, "No Detail");
        assert!(summary.headline().contains("not faults"));
        assert_eq!(summarize("").headline(), "No power-saving suggestions.");
    }
}
