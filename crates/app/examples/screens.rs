//! Renders every page with the demo PC, in light and dark, to PNG files:
//! `cargo run --example screens -- docs/screenshots`

use sentinal_app::state::State;
use sentinal_app::{AppWindow, Page, view};
use sentinal_core::tools::{Outcome, Tool, Verdict};
use sentinal_core::{demo, fmt};
use slint::ComponentHandle;

const PAGES: [(Page, &str); 11] = [
    (Page::Overview, "overview"),
    (Page::Live, "live"),
    (Page::Drives, "drives"),
    (Page::Crashes, "crashes"),
    (Page::Security, "security"),
    (Page::Network, "network"),
    (Page::Startup, "startup"),
    (Page::Hardware, "hardware"),
    (Page::History, "history"),
    (Page::Repair, "repair"),
    (Page::Settings, "settings"),
];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = std::env::args().nth(1).unwrap_or_else(|| "screens".into());
    std::fs::create_dir_all(&folder)?;
    let window = AppWindow::new()?;
    view::prepare(&window, r"C:\Users\You\AppData\Roaming\MasterSentinal");

    let now = fmt::now();
    let mut state = State { snapshot: demo::snapshot(now), minutes: demo::minutes(now), ..Default::default() };
    for step in 0..90 {
        state.add_live(demo::live(now, step));
    }
    state.scan_done(state.snapshot.deep.clone(), Vec::new(), demo::changes(now), now);
    state.diagnose(now);
    let found =
        Outcome { verdict: Verdict::Found, summary: "Damaged Windows files found. Run both repairs below, the image first.".into() };
    state.tool_done(Tool::FileCheck, found);
    view::show_settings(&window, &state.settings);
    view::show_live(&window, &state);
    view::show_checks(&window, &state, now);

    window.window().set_size(slint::LogicalSize::new(1080.0, 740.0));
    window.show()?;
    for (theme, name) in [(1, "light"), (2, "dark")] {
        window.set_theme(theme);
        // The window's own background follows one picture later.
        window.window().take_snapshot()?;
        for (page, page_name) in PAGES {
            window.set_page(page);
            let picture = window.window().take_snapshot()?;
            image::save_buffer(
                format!("{folder}/{page_name}-{name}.png"),
                picture.as_bytes(),
                picture.width(),
                picture.height(),
                image::ColorType::Rgba8,
            )?;
        }
    }
    Ok(())
}
