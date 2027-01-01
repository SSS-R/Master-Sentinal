//! Connects the screens to the PC. Everything slow runs on other threads,
//! which report back through [`with_app`].

use sentinal_app::alerts::Alerts;
use sentinal_app::state::State;
use sentinal_app::{AppWindow, Data, view};
use sentinal_core::history::Recorder;
use sentinal_core::model::Live;
use sentinal_core::report::{Format, Report};
use sentinal_core::rules::Severity;
use sentinal_core::tools::{self, Tool, Verdict};
use sentinal_core::{brand, fmt, redact};
use sentinal_win as win;
use slint::{CloseRequestResponse, ComponentHandle, Timer};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::{self, Thread};
use std::time::Duration;

const PACE_SHOWN_MS: u64 = 2_000;
const PACE_HIDDEN_MS: u64 = 10_000;
/// How often the slower checks repeat while the window is closed.
const RESCAN_HIDDEN_SECS: i64 = 6 * 3600;

struct App {
    window: AppWindow,
    state: RefCell<State>,
    alerts: RefCell<Alerts>,
    /// Title and text of a warning that waits for a full-screen app to end.
    held_warning: RefCell<Option<(String, String)>>,
    recorder: RefCell<Recorder>,
    store: Option<win::Store>,
    tray: RefCell<Option<win::Tray>>,
    /// Checks that wait for their turn behind the one that runs.
    queue: RefCell<Vec<Tool>>,
    running: RefCell<win::Running>,
    pace: Arc<AtomicU64>,
    live_thread: Thread,
    /// Started by Windows at sign-in, and the first scan is not done yet.
    signing_in: Cell<bool>,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

/// Runs `job` on the window's thread.
fn with_app(job: impl FnOnce(&Rc<App>) + Send + 'static) {
    // Fails only when the app is closing.
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(app) = APP.with_borrow(Clone::clone) {
            job(&app);
        }
    });
}

pub fn run() {
    win::show_crashes();
    let Some(_instance) = win::SingleInstance::acquire() else { return };
    let window = AppWindow::new().expect("Windows gave the app no window");
    let store = win::Store::open();
    let settings = store.as_ref().map(win::Store::settings).unwrap_or_default();
    let mut state = State { settings, ..Default::default() };
    state.snapshot.elevated = win::is_elevated();
    if let Some(store) = &store {
        state.minutes = store.load_history();
        state.changes = store.changes();
    }
    let folder = store.as_ref().map(|s| s.folder().display().to_string()).unwrap_or_default();
    view::prepare(&window, &folder);
    view::show_settings(&window, &state.settings);
    window.global::<Data>().set_starts_at_sign_in(win::starts_at_sign_in());

    let in_background = std::env::args().any(|a| a == win::BACKGROUND) && state.settings.keep_watching;
    let pace = Arc::new(AtomicU64::new(if in_background { PACE_HIDDEN_MS } else { PACE_SHOWN_MS }));
    let live_thread = read_live(pace.clone());
    let app = Rc::new(App {
        window,
        state: RefCell::new(state),
        alerts: RefCell::default(),
        held_warning: RefCell::default(),
        recorder: RefCell::default(),
        store,
        tray: RefCell::new(start_tray()),
        queue: RefCell::default(),
        running: RefCell::default(),
        pace,
        live_thread,
        signing_in: Cell::new(in_background),
    });
    APP.set(Some(app.clone()));
    connect(&app);
    app.show_tray();
    app.scan();
    if !in_background {
        app.window.show().expect("Windows did not show the window");
        with_app(|_| win::fit_to_screen());
    }
    // The window can be closed while the app keeps watching.
    let _ = slint::run_event_loop_until_quit();
    APP.set(None);
}

fn read_live(pace: Arc<AtomicU64>) -> Thread {
    let body = move || {
        let mut reader = win::LiveReader::new();
        // Loads are averages between two readings.
        thread::sleep(Duration::from_millis(300));
        loop {
            let live = reader.read();
            with_app(move |app| app.add_live(live));
            thread::park_timeout(Duration::from_millis(pace.load(Ordering::Relaxed)));
        }
    };
    thread::spawn(body).thread().clone()
}

fn start_tray() -> Option<win::Tray> {
    win::Tray::start(|event| {
        with_app(move |app| match event {
            win::TrayEvent::Open => app.open_window(),
            win::TrayEvent::Quit => app.quit(),
        })
    })
}

fn connect(app: &Rc<App>) {
    /// Gives a callback its own reference to the app.
    macro_rules! on {
        ($target:expr, $register:ident, |$app:ident $(, $argument:ident)*| $body:expr) => {{
            let target = &$target;
            let $app = Rc::downgrade(app);
            target.$register(move |$($argument),*| {
                if let Some($app) = $app.upgrade() { $body }
            });
        }};
    }
    let data = app.window.global::<Data>();
    on!(data, on_open_page, |app, page| app.window.set_page(page));
    on!(data, on_scan, |app| app.scan());
    on!(data, on_restart_as_admin, |app| app.restart_as_admin());
    on!(data, on_save_report, |app| app.save_report());
    on!(data, on_copy_report, |app| {
        app.window.invoke_copy(app.report(Format::Markdown).into());
        app.notice("Copied. Paste it into a forum post or a message.");
    });
    data.on_show_file(|path| win::reveal_in_explorer(&path));
    data.on_open(|target| {
        win::open(match target.as_str() {
            "source" => brand::REPO_URL,
            "releases" => brand::RELEASES_URL,
            "issues" => brand::ISSUES_URL,
            settings_or_folder => settings_or_folder,
        })
    });
    on!(data, on_test_network, |app| app.test_network());
    on!(data, on_test_speed, |app| app.test_speed());
    on!(data, on_run_tool, |app, id, volume| {
        if let Some(tool) = view::tool(id) {
            app.run_tool(tool, volume.into());
        }
    });
    on!(data, on_run_all_checks, |app| {
        app.queue.borrow_mut().extend(tools::CHECKS.iter().rev());
        app.next_tool();
    });
    on!(data, on_stop_tool, |app| {
        app.queue.borrow_mut().clear();
        app.running.borrow().stop();
    });
    on!(data, on_settings_changed, |app| app.settings_changed());
    on!(data, on_delete_history, |app| app.delete_history());
    on!(app.window, on_page_changed, |app| app.window.set_notice("".into()));

    let weak = Rc::downgrade(app);
    app.window.window().on_close_requested(move || {
        let Some(app) = weak.upgrade() else { return CloseRequestResponse::HideWindow };
        if app.tool_is_running() {
            return CloseRequestResponse::KeepWindowShown;
        }
        // Without the icon there would be no way back to the window.
        if app.state.borrow().settings.keep_watching && app.tray.borrow().is_some() {
            app.set_pace(PACE_HIDDEN_MS);
        } else {
            let _ = slint::quit_event_loop();
        }
        CloseRequestResponse::HideWindow
    });
}

impl App {
    fn notice(&self, text: &str) {
        self.window.set_notice(text.into());
        let window = self.window.as_weak();
        let text = slint::SharedString::from(text);
        Timer::single_shot(Duration::from_secs(8), move || {
            // A newer notice keeps its own eight seconds.
            if let Some(window) = window.upgrade().filter(|w| w.get_notice() == text) {
                window.set_notice("".into());
            }
        });
    }

    /// Says why the app cannot close now.
    fn tool_is_running(&self) -> bool {
        let Some((tool, _)) = self.state.borrow().running else { return false };
        self.notice(&format!("{} is still running. Stop it on the Repair page first, or let it finish.", tool.info().name));
        true
    }

    fn set_pace(&self, pace_ms: u64) {
        if self.pace.swap(pace_ms, Ordering::Relaxed) > pace_ms {
            self.live_thread.unpark();
        }
    }

    fn open_window(&self) {
        let _ = self.window.show();
        win::fit_to_screen();
        win::bring_to_front();
        self.set_pace(PACE_SHOWN_MS);
        self.refresh_all();
    }

    fn quit(&self) {
        if self.tool_is_running() {
            self.open_window();
        } else {
            let _ = slint::quit_event_loop();
        }
    }

    fn show_tray(&self) {
        if let Some(tray) = &*self.tray.borrow() {
            tray.show(self.state.borrow().settings.keep_watching);
        }
    }

    fn refresh_all(&self) {
        view::show_live(&self.window, &self.state.borrow());
        view::show_checks(&self.window, &self.state.borrow(), fmt::now());
    }

    fn add_live(self: &Rc<Self>, live: Live) {
        let now = live.at;
        let finished = self.recorder.borrow_mut().add(&live);
        let changed = {
            let mut state = self.state.borrow_mut();
            state.add_live(live);
            if let Some(minute) = finished {
                if let Some(store) = &self.store {
                    store.add_minute(&minute);
                }
                state.add_minute(minute);
            }
            state.diagnose(now)
        };
        let state = self.state.borrow();
        if !self.window.window().is_visible() {
            self.warn_about_news();
            let due = state.scanned_at.is_some_and(|at| now - at > RESCAN_HIDDEN_SECS);
            drop(state);
            if due {
                self.scan();
            }
            return;
        }
        self.alerts.borrow_mut().update(&state.diagnosis, now);
        self.held_warning.take();
        self.set_pace(if self.window.window().is_minimized() { PACE_HIDDEN_MS } else { PACE_SHOWN_MS });
        view::show_live(&self.window, &state);
        if changed {
            view::show_checks(&self.window, &state, now);
        }
    }

    /// Findings that turned up while nobody was looking at the window.
    fn warn_about_news(&self) {
        let state = self.state.borrow();
        let mut alerts = self.alerts.borrow_mut();
        let mut news = alerts.update(&state.diagnosis, fmt::now());
        // At sign-in, known problems that can wait do not greet the user.
        if self.signing_in.get() {
            news.retain(|finding| finding.severity == Severity::Critical);
            self.signing_in.set(state.scanned_at.is_none());
        }
        let mut held = self.held_warning.borrow_mut();
        if let Some(first) = news.first() {
            let more = if news.len() > 1 { format!(" And {} more.", news.len() - 1) } else { String::new() };
            *held = Some((first.title.clone(), format!("{}{more}", first.action)));
        }
        // Windows would drop it during a game or a film.
        if held.is_some()
            && !win::in_full_screen()
            && let (Some(tray), Some((title, text))) = (&*self.tray.borrow(), held.take())
        {
            tray.warn(&title, &text);
        }
    }

    fn scan(&self) {
        if std::mem::replace(&mut self.state.borrow_mut().scanning, true) {
            return;
        }
        view::show_checks(&self.window, &self.state.borrow(), fmt::now());
        let store = self.store.clone();
        thread::spawn(move || {
            let deep = win::collect_deep(|deep| {
                let deep = deep.clone();
                with_app(move |app| {
                    app.state.borrow_mut().scan_progress(deep);
                    app.rediagnose();
                });
            });
            let growth = store.as_ref().map(|s| s.remember(&deep)).unwrap_or_default();
            let changes = store.as_ref().map(win::Store::changes).unwrap_or_default();
            with_app(move |app| {
                app.state.borrow_mut().scan_done(deep, growth, changes, fmt::now());
                app.rediagnose();
            });
        });
    }

    fn rediagnose(&self) {
        let now = fmt::now();
        self.state.borrow_mut().diagnose(now);
        view::show_checks(&self.window, &self.state.borrow(), now);
    }

    fn restart_as_admin(&self) {
        if self.tool_is_running() {
            return;
        }
        // The new copy would find the tray window and hand over to this one.
        self.tray.take();
        thread::spawn(|| {
            let started = win::restart_elevated();
            with_app(move |app| {
                if started {
                    let _ = slint::quit_event_loop();
                } else {
                    app.tray.replace(start_tray());
                    app.show_tray();
                }
            });
        });
    }

    fn report(&self, format: Format) -> String {
        let state = self.state.borrow();
        let names = self.window.global::<Data>().get_report_names();
        let (mut snapshot, mut diagnosis) = (state.snapshot.clone(), state.diagnosis.clone());
        if !names {
            let identity = win::identity();
            snapshot = redact::snapshot(&snapshot, &identity);
            diagnosis = redact::diagnosis(&diagnosis, &identity);
        }
        Report { made_at: fmt::now(), snapshot: &snapshot, diagnosis: &diagnosis, tools: &state.outcomes, anonymous: !names }.write(format)
    }

    fn save_report(&self) {
        const KINDS: [(&str, &str); 4] = [("Web page", "html"), ("Text for a forum", "md"), ("Spreadsheet", "csv"), ("Data", "json")];
        const FORMATS: [Format; 4] = [Format::Html, Format::Markdown, Format::Csv, Format::Json];
        let name = format!("{} report", brand::PRODUCT);
        thread::spawn(move || {
            let Some((path, kind)) = win::save_dialog(&name, &KINDS) else { return };
            with_app(move |app| app.write_report(path, FORMATS[kind]));
        });
    }

    fn write_report(&self, path: PathBuf, format: Format) {
        match std::fs::write(&path, self.report(format)) {
            Ok(()) => self.notice(&format!("Saved as {}.", path.display())),
            Err(error) => self.notice(&format!("The report was not saved: {error}")),
        }
    }

    fn test_network(&self) {
        self.window.global::<Data>().set_network_busy(true);
        thread::spawn(|| {
            let network = win::test_connection();
            with_app(move |app| {
                app.state.borrow_mut().snapshot.deep.network = network;
                app.window.global::<Data>().set_network_busy(false);
                app.rediagnose();
            });
        });
    }

    fn test_speed(&self) {
        let data = self.window.global::<Data>();
        data.set_network_busy(true);
        data.set_speed("Measuring for about 16 seconds…".into());
        thread::spawn(|| {
            let text = match win::speed_test() {
                Ok(speed) => format!("{:.0} Mbps down, {:.0} Mbps up.", speed.down_mbps, speed.up_mbps),
                Err(error) => format!("The speed could not be measured: {error}"),
            };
            with_app(move |app| {
                let data = app.window.global::<Data>();
                data.set_network_busy(false);
                data.set_speed(text.into());
            });
        });
    }

    fn next_tool(&self) {
        let next = self.queue.borrow_mut().pop();
        if let Some(tool) = next {
            self.run_tool(tool, String::new());
        }
    }

    fn run_tool(&self, tool: Tool, volume: String) {
        if self.state.borrow().running.is_some() {
            return;
        }
        let running = win::Running::default();
        self.running.replace(running.clone());
        self.show_tool(tool, None);
        thread::spawn(move || {
            let mut last = None;
            let outcome = win::run_tool(tool, &volume, &running, |percent| {
                if last.replace(percent) != Some(percent) {
                    with_app(move |app| app.show_tool(tool, Some(percent)));
                }
            });
            with_app(move |app| {
                if outcome.verdict == Verdict::Stopped {
                    app.queue.borrow_mut().clear();
                }
                app.state.borrow_mut().tool_done(tool, outcome);
                view::show_tools(&app.window, &app.state.borrow());
                app.next_tool();
            });
        });
    }

    fn show_tool(&self, tool: Tool, progress: Option<u8>) {
        self.state.borrow_mut().running = Some((tool, progress));
        view::show_tools(&self.window, &self.state.borrow());
    }

    fn settings_changed(&self) {
        let settings = view::read_settings(&self.window);
        let data = self.window.global::<Data>();
        let at_sign_in = settings.keep_watching && data.get_starts_at_sign_in();
        if at_sign_in != win::starts_at_sign_in() {
            win::start_at_sign_in(at_sign_in);
        }
        data.set_starts_at_sign_in(win::starts_at_sign_in());
        self.window.set_theme(data.get_theme());
        if let Some(store) = &self.store {
            store.save_settings(&settings);
        }
        self.state.borrow_mut().settings = settings;
        self.show_tray();
        self.rediagnose();
    }

    fn delete_history(&self) {
        if let Some(store) = &self.store {
            store.clear_history();
        }
        {
            let mut state = self.state.borrow_mut();
            state.minutes.clear();
            state.changes.clear();
            state.growth.clear();
        }
        self.rediagnose();
        self.notice("The history is deleted.");
    }
}
