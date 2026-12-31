//! `sentinal`: one diagnosis, then exit.

#[cfg(not(windows))]
fn main() {
    eprintln!("This program reads Windows PCs and runs only on Windows.");
    std::process::exit(3);
}

#[cfg(windows)]
fn main() {
    std::process::exit(windows::run());
}

#[cfg(windows)]
mod windows {
    use sentinal_core::model::Snapshot;
    use sentinal_core::report::Report;
    use sentinal_core::rules::{self, Severity};
    use sentinal_core::settings::Settings;
    use sentinal_core::{brand, fmt, redact};
    use sentinal_win as win;
    use std::io::Write;
    use std::time::Duration;

    const USAGE: &str = "\
Usage: sentinal [options]

Without options, prints what is wrong with this PC and what to do about it.

  --json        print everything as JSON
  --markdown    print a report to paste into a forum post
  --html        print a report as a web page
  --csv         print a report for a spreadsheet
  --names       keep user name, PC name and serial numbers in the report
  --network     also test the connection (contacts the router and 1.1.1.1)
  --version     print the version

Exit code: 0 no problems, 1 problems, 2 problems to act on now, 3 wrong use.
Some checks need an elevated prompt; the output names the ones that did not run.";

    #[derive(PartialEq)]
    enum Format {
        Text,
        Json,
        Markdown,
        Html,
        Csv,
    }

    pub fn run() -> i32 {
        let (mut format, mut names, mut network) = (Format::Text, false, false);
        for argument in std::env::args().skip(1) {
            match argument.as_str() {
                "--json" => format = Format::Json,
                "--markdown" => format = Format::Markdown,
                "--html" => format = Format::Html,
                "--csv" => format = Format::Csv,
                "--names" => names = true,
                "--network" => network = true,
                "--version" => {
                    println!("{} {}", brand::PRODUCT, brand::VERSION);
                    return 0;
                }
                "--help" | "-h" => {
                    println!("{USAGE}");
                    return 0;
                }
                other => {
                    eprintln!("Unknown option: {other}\n\n{USAGE}");
                    return 3;
                }
            }
        }

        let mut reader = win::LiveReader::new();
        let mut deep = win::collect_deep(|_| ());
        if network {
            deep.network = win::test_connection();
        }
        // Loads are averages since the reader was made.
        std::thread::sleep(Duration::from_millis(500));
        let mut snapshot = Snapshot { elevated: win::is_elevated(), live: reader.read(), deep };
        if !names {
            snapshot = redact::snapshot(&snapshot, &win::identity());
        }
        let made_at = fmt::now();
        let diagnosis = rules::diagnose(&snapshot, &Settings::default(), &[], made_at);
        let report = Report { made_at, snapshot: &snapshot, diagnosis: &diagnosis, tools: &[], anonymous: !names };
        let text = match format {
            Format::Json => report.json(),
            Format::Markdown => report.markdown(),
            Format::Html => report.html(),
            Format::Csv => report.csv(),
            Format::Text => plain(&diagnosis),
        };
        // A closed pipe, as in `sentinal | more`, is not an error.
        let _ = writeln!(std::io::stdout(), "{text}");
        match diagnosis.worst() {
            Some(Severity::Critical) => 2,
            Some(Severity::Warning) => 1,
            _ => 0,
        }
    }

    fn plain(diagnosis: &rules::Diagnosis) -> String {
        let mut out = format!("{}. {}.\n", diagnosis.headline(), diagnosis.coverage());
        for finding in &diagnosis.findings {
            out += &format!("\n[{}] {}\n  {}\n", finding.severity.label(), finding.title, finding.detail);
            for line in &finding.evidence {
                out += &format!("    - {line}\n");
            }
            out += &format!("  What to do: {}\n", finding.action);
        }
        if !diagnosis.unread.is_empty() {
            out += "\nNot checked:\n";
            for (check, reason) in &diagnosis.unread {
                out += &format!("  - {check}: {reason}\n");
            }
        }
        out
    }
}
