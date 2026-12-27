//! Keep history I/O, projection fitting and chart IPC off the taskbar thread.
//! Only the widget's own history file is written. The tray may be running and
//! pruning or importing its histories at the same time.
use std::path::Path;
use std::process::{Child, Command};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
};

use super::data::{Feed, Provider};
use crate::chart_data::{ChartData, ChartProvider};
use crate::forecast::ForecastSettings;
use crate::history::{valid_timestamp_ms, HistoryStore};
use crate::history_view::format_daily_usage_detail;
use crate::ipc::{
    split_history_event, HISTORY_EVENT_CLOSED, HISTORY_EVENT_READY, WM_HISTORY_EVENT,
};
use crate::localtime::{format_date, TimeZone};
use crate::model::Usage;
use crate::settings::{ForecastMethod, QuietHoursMode, Settings, ThemeChoice};
use crate::timefmt::now_unix;
use crate::{chart_window, history_file, importer, paths};

fn chart(provider: Provider) -> ChartProvider {
    match provider {
        Provider::Codex => ChartProvider::Codex,
        Provider::Claude => ChartProvider::Claude,
    }
}

#[derive(Clone, PartialEq)]
struct Input {
    usage: Option<Usage>,
    fresh: bool,
    visible: bool,
    dark: bool,
    forecast: ForecastSettings,
    minute: i64,
}

#[derive(Default)]
struct Summary {
    weekly: String,
    five_hour: String,
    daily: [Option<f64>; 7],
    credits: [Option<f64>; 7],
    labels: [String; 7],
    details: [String; 7],
    credit_details: [String; 7],
}

fn record(widget: &Path, input: &Input, now: i64, zone: TimeZone) -> HistoryStore {
    let mut store = HistoryStore::open(widget, zone, now);
    if let Some(usage) = input.usage.as_ref().filter(|_| input.fresh) {
        store.observe(usage, now);
    }
    store
}

fn build(mut store: HistoryStore, tray: &Path, input: &Input, now: i64) -> (ChartData, Summary) {
    // HistoryStore::open may write back a pruned file, so never use it on the
    // tray's file. This combined store is dropped after producing the views.
    if let Some(mut samples) = history_file::read_samples(tray) {
        // The tray can poll in between widget refreshes. A projection must
        // start at the last point plotted, which is the reading on display.
        if let Some(end) = input
            .usage
            .as_ref()
            .filter(|_| input.fresh)
            .and_then(valid_timestamp_ms)
        {
            samples.retain(|sample| sample.timestamp_ms <= end);
        }
        store.merge_for_display(samples, now);
    }
    let mut settings = Settings::default();
    settings.theme = if input.dark {
        ThemeChoice::Dark
    } else {
        ThemeChoice::Light
    };
    settings.forecast_method = input.forecast.method;
    settings.quiet_hours_mode = input.forecast.quiet_hours;
    settings.show_projected_usage = true;
    let data = ChartData::build(&store, input.usage.as_ref(), input.fresh, &settings, now);
    let days = store.daily_usage(now);
    let summary = Summary {
        weekly: data.weekly.forecast.clone(),
        five_hour: data
            .five_hour
            .as_ref()
            .map(|w| w.forecast.clone())
            .unwrap_or_default(),
        daily: days.map(|day| day.used_percent),
        credits: days.map(|day| day.credits_used),
        labels: days.map(|day| format_date(day.date, "ddd")),
        details: days.map(|day| format_daily_usage_detail(&day)),
        credit_details: days.map(|mut day| {
            if day.credits_used.is_none() {
                return format!("{} · No credit data", format_date(day.date, "ddd, MMM d"));
            }
            day.used_percent = None;
            format_daily_usage_detail(&day)
        }),
    };
    (data, summary)
}

#[derive(Clone, Copy)]
struct Target {
    hwnd: usize,
    pid: u32,
}

impl Target {
    fn valid(self) -> bool {
        let mut owner = 0;
        // SAFETY: the query only writes to the local process id.
        unsafe { GetWindowThreadProcessId(self.hwnd as HWND, &mut owner) };
        owner != 0 && owner == self.pid
    }
}

#[derive(Clone)]
struct Request {
    host: usize,
    provider: ChartProvider,
    // A newly ready chart can use the last completed data immediately.
    input: Option<Input>,
    target: Option<Target>,
}

enum Job {
    Refresh(Request),
    Imported(importer::ScanOutcome),
    Stop,
}

#[derive(Default)]
struct Backfill {
    session: Option<importer::Session>,
    running: Option<JoinHandle<()>>,
}

impl Backfill {
    fn sync(
        &mut self,
        store: &mut HistoryStore,
        input: &Input,
        outcome: Option<importer::ScanOutcome>,
        now: i64,
        jobs: &Sender<Job>,
    ) {
        if let Some(outcome) = outcome {
            self.running.take();
            if let Some(session) = &mut self.session {
                session.scan_finished(outcome, store, now);
            }
        }
        let Some(usage) = input.usage.as_ref().filter(|_| input.visible) else {
            self.cancel();
            return;
        };
        if !input.fresh || self.running.is_some() || store.import_completed() {
            return;
        }
        let session = self
            .session
            .get_or_insert_with(|| importer::Session::new(importer::default_codex_home()));
        if let Some(request) = session.request_scan(store, usage, now) {
            let jobs = jobs.clone();
            self.running = Some(thread::spawn(move || {
                let outcome = importer::scan(request, &importer::SystemStopwatch::start());
                let _ = jobs.send(Job::Imported(outcome));
            }));
        }
    }

    fn cancel(&mut self) {
        if let Some(session) = self.session.take() {
            session.cancel();
        }
    }
}

impl Drop for Backfill {
    fn drop(&mut self) {
        self.cancel();
        if let Some(scan) = self.running.take() {
            let _ = scan.join();
        }
    }
}

fn work(requests: Receiver<Job>, jobs: Sender<Job>, results: Sender<(usize, Summary)>) {
    let mut data = [ChartData::empty(now_unix()), ChartData::empty(now_unix())];
    let mut import = Backfill::default();
    let mut codex: Option<Request> = None;
    for job in requests {
        let (request, outcome) = match job {
            Job::Refresh(request) => {
                if request.provider == ChartProvider::Codex {
                    if request.input.is_some() {
                        codex = Some(request.clone());
                    } else if let Some(latest) = &mut codex {
                        latest.target = request.target;
                    }
                }
                (request, None)
            }
            Job::Imported(outcome) => {
                // The chart, display options and live reading can all change
                // during a scan. Rebuild using the most recent request.
                let Some(latest) = codex.clone() else {
                    continue;
                };
                (latest, Some(outcome))
            }
            Job::Stop => break,
        };
        let index = request.provider.code();
        let host = request.host as HWND;
        if let Some(input) = request.input {
            let name = match request.provider {
                ChartProvider::Codex => paths::CODEX_HISTORY_FILE,
                ChartProvider::Claude => paths::CLAUDE_HISTORY_FILE,
            };
            let now = now_unix();
            let mut store = record(
                &paths::data_file(&format!("taskbar-{name}")),
                &input,
                now,
                TimeZone::system(),
            );
            if request.provider == ChartProvider::Codex {
                import.sync(&mut store, &input, outcome, now, &jobs);
            }
            let (updated, summary) = build(store, &paths::data_file(name), &input, now);
            data[index] = updated;
            if results.send((index, summary)).is_err() {
                break;
            }
            // SAFETY: zero is an internal wakeup. No pointers or account data
            // travel with the message, even if the host has already closed.
            unsafe { PostMessageW(host, WM_HISTORY_EVENT, 0, 0) };
        }
        if let Some(target) = request.target.filter(|target| target.valid()) {
            chart_window::send_data(host, target.hwnd as HWND, &data[index]);
        }
    }
}

#[derive(Default)]
struct Entry {
    requested: Option<Input>,
    summary: Summary,
    process: Option<Child>,
    target: Option<Target>,
}

impl Entry {
    fn alive(&mut self) -> bool {
        if self
            .process
            .as_mut()
            .is_some_and(|child| matches!(child.try_wait(), Ok(None)))
        {
            return true;
        }
        self.process = None;
        self.target = None;
        false
    }
}

pub struct History {
    entries: [Entry; 2],
    requests: Sender<Job>,
    results: Receiver<(usize, Summary)>,
    worker: Option<JoinHandle<()>>,
}

impl History {
    pub fn new() -> Self {
        let (tx, requests) = mpsc::channel();
        let (results, rx) = mpsc::channel();
        let jobs = tx.clone();
        Self {
            entries: Default::default(),
            requests: tx,
            results: rx,
            worker: Some(thread::spawn(move || work(requests, jobs, results))),
        }
    }

    pub fn sync(
        &mut self,
        host: HWND,
        feed: &Feed,
        visible: &[Provider],
        dark: bool,
        method: ForecastMethod,
        quiet: QuietHoursMode,
    ) {
        let minute = now_unix() / 60;
        for provider in [Provider::Codex, Provider::Claude] {
            let reading = feed.reading(provider);
            let visible = visible.contains(&provider);
            let provider = chart(provider);
            let entry = &mut self.entries[provider.code()];
            let input = Input {
                // Keep the numeric balance alongside the windows. Exclude banked
                // reset IDs and account metadata.
                usage: reading.usage.as_ref().map(|u| {
                    let mut sample =
                        Usage::from_windows(u.updated_at, u.five_hour.clone(), u.weekly.clone());
                    sample.credits = u.credits;
                    sample
                }),
                fresh: !reading.stale,
                visible,
                dark,
                forecast: ForecastSettings {
                    method,
                    quiet_hours: quiet,
                },
                minute,
            };
            if entry.requested.as_ref() == Some(&input) {
                continue;
            }
            entry.requested = Some(input.clone());
            entry.alive();
            let _ = self.requests.send(Job::Refresh(Request {
                host: host as usize,
                provider,
                input: Some(input),
                target: entry.target,
            }));
        }
    }

    pub fn open(&mut self, host: HWND, provider: Provider) {
        let provider = chart(provider);
        let entry = &mut self.entries[provider.code()];
        if entry.alive() {
            if let Some(target) = entry.target.filter(|target| target.valid()) {
                chart_window::bring_to_front(target.hwnd as HWND);
            }
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        if let Ok(child) = Command::new(exe)
            .args(chart_window::launch_arguments(host, provider))
            .spawn()
        {
            // SAFETY: this is the chart process we just started.
            unsafe { AllowSetForegroundWindow(child.id()) };
            entry.process = Some(child);
        }
    }

    pub fn event(&mut self, host: HWND, wp: WPARAM, lp: LPARAM) {
        if wp == 0 && lp == 0 {
            for (index, summary) in self.results.try_iter() {
                self.entries[index].summary = summary;
            }
            return;
        }
        let (event, code) = split_history_event(wp);
        let Some(provider) = ChartProvider::from_code(code) else {
            return;
        };
        let entry = &mut self.entries[code];
        match event {
            HISTORY_EVENT_READY if entry.alive() => {
                let Some(child) = &entry.process else { return };
                let target = Target {
                    hwnd: lp as usize,
                    pid: child.id(),
                };
                if !target.valid() {
                    return;
                }
                entry.target = Some(target);
                let _ = self.requests.send(Job::Refresh(Request {
                    host: host as usize,
                    provider,
                    input: None,
                    target: entry.target,
                }));
            }
            HISTORY_EVENT_CLOSED
                if entry
                    .target
                    .is_some_and(|target| target.hwnd == lp as usize) =>
            {
                entry.target = None;
            }
            _ => {}
        }
    }

    fn summary(&self, provider: Provider) -> &Summary {
        &self.entries[chart(provider).code()].summary
    }

    pub fn forecast(&self, provider: Provider, weekly: bool) -> &str {
        let s = self.summary(provider);
        if weekly {
            &s.weekly
        } else {
            &s.five_hour
        }
    }

    pub fn daily(&self, provider: Provider) -> &[Option<f64>; 7] {
        &self.summary(provider).daily
    }

    pub fn credits(&self) -> &[Option<f64>; 7] {
        &self.summary(Provider::Codex).credits
    }

    pub fn day_label(&self, provider: Provider, index: usize) -> &str {
        &self.summary(provider).labels[index]
    }

    pub fn day_detail(&self, provider: Provider, index: usize, show_credits: bool) -> &str {
        let summary = self.summary(provider);
        let details = if show_credits {
            &summary.credit_details
        } else {
            &summary.details
        };
        details.get(index).map_or("", String::as_str)
    }
}

impl Drop for History {
    fn drop(&mut self) {
        let _ = self.requests.send(Job::Stop);
        for entry in &mut self.entries {
            if let Some(target) = entry.target.filter(|target| target.valid()) {
                // SAFETY: only our chart process receives the close request.
                unsafe { PostMessageW(target.hwnd as HWND, WM_CLOSE, 0, 0) };
            }
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        for entry in &mut self.entries {
            if let Some(mut process) = entry.process.take() {
                while matches!(process.try_wait(), Ok(None)) {
                    if Instant::now() >= deadline {
                        if process.kill().is_ok() {
                            let _ = process.wait();
                        }
                        break;
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            }
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::tests::{open, snapshot, TempDir, DAY, HOUR, NOW};

    fn view(widget: &Path, tray: &Path, input: &Input, now: i64) -> (ChartData, Summary) {
        build(
            record(widget, input, now, TimeZone::utc()),
            tray,
            input,
            now,
        )
    }

    #[test]
    fn only_visible_fresh_codex_starts_a_one_time_background_import() {
        let dir = TempDir::new("taskbar-backfill");
        let home = dir.file("home");
        let widget = dir.file("widget.json");
        std::fs::create_dir_all(home.join("sessions")).unwrap();
        let log = serde_json::json!({
            "timestamp": "2026-10-09T11:59:17.000Z",
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "rate_limits": {
                    "limit_id": "codex",
                    "secondary": {"window_minutes": 10080, "used_percent": 98, "resets_at": NOW + DAY},
                    "credits": {"balance": "27.5"}
                }
            }
        });
        std::fs::write(home.join("sessions/sample.jsonl"), format!("{log}\n")).unwrap();
        let mut usage = snapshot(NOW, 100., Some(NOW + DAY));
        usage.five_hour = None;
        usage.credits = Some(crate::model::Credits::Balance(15.0));
        let input = Input {
            usage: Some(usage),
            fresh: true,
            visible: true,
            dark: true,
            forecast: ForecastSettings::default(),
            minute: NOW / 60,
        };
        let (jobs, requests) = mpsc::channel();
        let backfill = || Backfill {
            session: Some(importer::Session::new(home.clone())),
            running: None,
        };
        let mut store = record(&widget, &input, NOW, TimeZone::utc());
        for ineligible in [
            Input {
                visible: false,
                ..input.clone()
            },
            Input {
                usage: None,
                ..input.clone()
            },
            Input {
                fresh: false,
                ..input.clone()
            },
        ] {
            let mut scan = backfill();
            scan.sync(&mut store, &ineligible, None, NOW, &jobs);
            assert!(scan.running.is_none());
        }
        let mut scan = backfill();
        scan.sync(&mut store, &input, None, NOW, &jobs);
        assert!(scan.running.is_some());
        let Job::Imported(outcome) = requests.recv_timeout(Duration::from_secs(5)).unwrap() else {
            panic!("expected the background scan result");
        };
        assert_eq!(store.samples().len(), 1, "no writes from the scanner");
        scan.sync(&mut store, &input, Some(outcome), NOW, &jobs);
        assert_eq!(store.daily_usage(NOW)[6].credits_used, Some(12.5));
        assert_eq!(store.daily_usage(NOW)[6].used_percent, Some(2.0));
        let mut reopened = open(&widget);
        assert!(reopened.import_completed());
        let mut restarted = backfill();
        restarted.sync(&mut reopened, &input, None, NOW, &jobs);
        assert!(restarted.running.is_none());
    }

    #[test]
    fn daily_history_counts_credit_spending_after_quota_runs_out() {
        let dir = TempDir::new("taskbar-credits");
        let tray = dir.file("absent.json");
        let widget = dir.file("widget.json");
        let input = |timestamp, balance| {
            let mut usage = snapshot(timestamp, 100., Some(NOW + DAY));
            usage.credits = Some(crate::model::Credits::Balance(balance));
            Input {
                usage: Some(usage),
                fresh: true,
                visible: true,
                dark: true,
                forecast: ForecastSettings::default(),
                minute: NOW / 60,
            }
        };
        let (_, initial) = view(&widget, &tray, &input(NOW - HOUR, 45.), NOW);
        assert_eq!(initial.credits[6], None);
        assert!(initial.credit_details[6].ends_with("No credit data"));
        let (chart, view) = view(&widget, &tray, &input(NOW, 32.5), NOW);
        assert_eq!(chart.credits_used, Some(12.5));
        assert_eq!(view.daily[6], Some(0.));
        assert_eq!(view.credits[6], Some(12.5));
        assert!(view.details[6].contains("12.5 credits"));
        assert!(view.credit_details[6].ends_with("12.5 credits used"));
        assert!(!view.details[6].contains("Partial coverage"));
    }

    #[test]
    fn credit_tab_only_describes_credits_when_the_quota_changes() {
        let dir = TempDir::new("taskbar-zero-credit");
        let mut store = open(&dir.file("widget.json"));
        for (timestamp, percent) in [(NOW - HOUR, 90.), (NOW, 97.)] {
            let mut usage = snapshot(timestamp, percent, Some(NOW + DAY));
            usage.credits = Some(crate::model::Credits::Balance(15.0));
            assert!(store.observe(&usage, NOW));
        }
        let input = Input {
            usage: None,
            fresh: false,
            visible: true,
            dark: true,
            forecast: ForecastSettings::default(),
            minute: NOW / 60,
        };
        let (_, summary) = build(store, &dir.file("absent.json"), &input, NOW);
        assert!(summary.details[6].ends_with("7% used"));
        assert!(summary.credit_details[6].ends_with("0 credits used"));
    }

    #[test]
    fn chart_and_widget_share_forecasts_without_writing_the_tray_file() {
        let dir = TempDir::new("taskbar-history");
        let tray = dir.file("tray.json");
        let widget = dir.file("widget.json");
        let reset = Some(NOW + 4 * DAY);
        let mut store = open(&tray);
        assert!(store.observe(&snapshot(NOW - HOUR, 20., reset), NOW));
        assert!(store.observe(&snapshot(NOW + 20, 26., reset), NOW + 20));
        let before = std::fs::read(&tray).unwrap();
        let input = Input {
            usage: Some(snapshot(NOW, 25., reset)),
            fresh: true,
            visible: true,
            dark: true,
            forecast: ForecastSettings::default(),
            minute: NOW / 60,
        };
        let (data, summary) = view(&widget, &tray, &input, NOW + 30);
        assert_eq!(data.weekly.points.len(), 2);
        assert_eq!(summary.daily[6], Some(5.));
        assert!(summary.details[6].contains("5%"));
        assert!(summary.credit_details[6].ends_with("No credit data"));
        assert_eq!(summary.weekly, data.weekly.forecast);
        assert_eq!(summary.five_hour, data.five_hour.unwrap().forecast);
        assert_eq!(open(&widget).samples().len(), 1);
        let stale = Input {
            fresh: false,
            usage: Some(snapshot(NOW + 60, 30., reset)),
            ..input
        };
        let (data, _) = view(&widget, &tray, &stale, NOW + 60);
        assert!(data.weekly.projection.is_none());
        assert_eq!(open(&widget).samples().len(), 1);
        assert_eq!(std::fs::read(&tray).unwrap(), before);
    }
}
