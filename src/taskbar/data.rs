//! Local readings and online fallbacks share one timeline per provider.
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::banked::Banked;
use super::local::CodexLocal;
use super::options::Options;
use crate::claude::{ClaudeClient, ClaudeReading};
use crate::codex;
use crate::history::PERCENT_TOLERANCE;
use crate::model::{Credits, LimitWindow, Usage};
use crate::settings::IconMetric;
use crate::timefmt::now_unix;

const FRESH_SECONDS: i64 = 30 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Codex,
    Claude,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Providers {
    Both,
    Codex,
    Claude,
    Active,
}

#[derive(Default)]
pub struct Reading {
    pub usage: Option<Usage>,
    pub busy: bool,
    pub stale: bool,
    local: bool,
}

impl Reading {
    pub fn window(&self, metric: IconMetric) -> Option<(&LimitWindow, bool)> {
        self.usage.as_ref()?.icon_window(metric)
    }

    fn usable(&self, provider: Provider) -> Option<bool> {
        if self.stale {
            return None;
        }
        // Either limit can block use, even if the tile displays the other one.
        let usage = self.usage.as_ref()?;
        let (limit, _) = usage.icon_window(IconMetric::Auto)?;
        let credits = match (provider, usage.credits) {
            (Provider::Codex, Some(Credits::Unlimited)) => true,
            (Provider::Codex, Some(Credits::Balance(balance))) => balance > 0.,
            _ => false,
        };
        Some(limit.used_percent < 100. || credits)
    }

    fn fresh_local(&self, provider: Provider, now: i64) -> bool {
        let age_limit = match provider {
            Provider::Codex => super::local::MAX_AGE,
            Provider::Claude => crate::claude::POLL_SECONDS - 1,
        };
        self.local
            && !self.stale
            && self.usage.as_ref().is_some_and(|usage| {
                (0..=age_limit).contains(&now.saturating_sub(usage.updated_at))
                    && usage.icon_window(IconMetric::Auto).is_some()
            })
    }

    fn complete_local(&self, provider: Provider, options: Options, now: i64) -> bool {
        self.fresh_local(provider, now)
            && self.usage.as_ref().is_some_and(|usage| {
                // Some Codex plans only report a weekly allowance. A five-hour
                // selection still warrants a check when that window is missing.
                usage.weekly.is_some()
                    && match provider {
                        Provider::Codex => {
                            (usage.credits.is_some()
                                || !(options.credits || options.history || options.credit_alert))
                                && (options.codex != IconMetric::FiveHour
                                    || usage.five_hour.is_some())
                        }
                        Provider::Claude => usage.five_hour.is_some(),
                    }
            })
    }

    // The two quota windows can reset independently, including during a failed poll.
    fn expire(&mut self, now: i64) -> bool {
        let Some(usage) = self.usage.as_mut() else {
            return false;
        };
        let mut changed = false;
        for slot in [&mut usage.weekly, &mut usage.five_hour] {
            if slot
                .as_ref()
                .and_then(|w| w.resets_at)
                .is_some_and(|end| end <= now)
            {
                *slot = None;
                changed = true;
            }
        }
        if !self.stale && now.saturating_sub(usage.updated_at) > FRESH_SECONDS {
            self.stale = true;
            changed = true;
        }
        changed
    }
}

/// Detect use from changes in account readings. A new cycle starts a new baseline.
fn consumed(previous: &Usage, next: &Usage, now: i64) -> bool {
    if previous.updated_at >= next.updated_at
        || next.updated_at > now
        || now.saturating_sub(previous.updated_at) > FRESH_SECONDS
        || previous.plan_type != next.plan_type
    {
        return false;
    }
    let spent = matches!((previous.credits, next.credits),
        (Some(Credits::Balance(before)), Some(Credits::Balance(after))) if after < before);
    spent
        || [
            (&previous.weekly, &next.weekly),
            (&previous.five_hour, &next.five_hour),
        ]
        .into_iter()
        .any(|(old, new)| {
            let (Some(old), Some(new)) = (old, new) else {
                return false;
            };
            old.resets_at == new.resets_at
                && new.resets_at.is_none_or(|end| end > now)
                && new.used_percent - old.used_percent > PERCENT_TOLERANCE
        })
}

enum Update {
    Codex(Result<Usage, Option<u64>>),
    Claude(Option<ClaudeReading>),
}

struct LocalReadings {
    mode: Providers,
    codex: Option<Usage>,
    claude: Option<Usage>,
}

// One disk reader, independent of potentially slow account requests. The UI
// only queues another check once the previous one has returned.
fn local_worker() -> (Sender<(Providers, Option<Usage>)>, Receiver<LocalReadings>) {
    let (requests, jobs) = mpsc::channel::<(Providers, Option<Usage>)>();
    let (results, inbox) = mpsc::channel();
    std::thread::spawn(move || {
        let mut codex = CodexLocal::default();
        let claude = ClaudeClient::default();
        for (mode, current) in jobs {
            let codex = if mode == Providers::Claude {
                None
            } else {
                codex.read(current.as_ref(), now_unix())
            };
            let claude = if mode == Providers::Codex {
                None
            } else {
                claude.read_local().map(|r| r.usage)
            };
            if results
                .send(LocalReadings {
                    mode,
                    codex,
                    claude,
                })
                .is_err()
            {
                break;
            }
        }
    });
    (requests, inbox)
}

// Each provider has at most one worker. If it was already polling when the
// user clicked, wait for that worker before issuing the requested refresh.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ManualCheck {
    Idle,
    Queued,
    Running,
}

impl ManualCheck {
    fn start(&mut self) -> bool {
        if *self != Self::Queued {
            return false;
        }
        *self = Self::Running;
        true
    }

    fn finish(&mut self) {
        if *self == Self::Running {
            *self = Self::Idle;
        }
    }
}

pub struct Feed {
    pub codex: Reading,
    pub claude: Reading,
    pub banked: Banked,
    tx: Sender<Update>,
    rx: Receiver<Update>,
    client: Arc<Mutex<ClaudeClient>>,
    local_tx: Sender<(Providers, Option<Usage>)>,
    local_rx: Receiver<LocalReadings>,
    local_busy: bool,
    codex_retry_at: i64,
    last_codex: Option<Instant>,
    last_claude: Option<Instant>,
    last_check: Option<Instant>,
    manual_codex: ManualCheck,
    manual_claude: ManualCheck,
    mode: Providers,
    last_active: Option<Provider>,
    last_activity_at: i64,
}

impl Feed {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let (local_tx, local_rx) = local_worker();
        Self {
            codex: Reading::default(),
            claude: Reading::default(),
            banked: Banked::load(),
            tx,
            rx,
            client: Arc::default(),
            local_tx,
            local_rx,
            local_busy: false,
            codex_retry_at: 0,
            last_codex: None,
            last_claude: None,
            last_check: None,
            manual_codex: ManualCheck::Idle,
            manual_claude: ManualCheck::Idle,
            mode: Providers::Both,
            last_active: None,
            last_activity_at: 0,
        }
    }

    pub fn reading(&self, provider: Provider) -> &Reading {
        match provider {
            Provider::Codex => &self.codex,
            Provider::Claude => &self.claude,
        }
    }

    pub fn visible(&self, mode: Providers) -> Vec<Provider> {
        use Provider::{Claude, Codex};
        match mode {
            Providers::Both => vec![Codex, Claude],
            Providers::Codex => vec![Codex],
            Providers::Claude => vec![Claude],
            Providers::Active => vec![self.active_provider()],
        }
    }

    fn active_provider(&self) -> Provider {
        use Provider::{Claude, Codex};
        match (self.codex.usable(Codex), self.claude.usable(Claude)) {
            (_, Some(false)) => Codex,
            (Some(false), Some(true)) => Claude,
            (None, Some(true)) => self.last_active.unwrap_or(Claude),
            _ => self.last_active.unwrap_or(Codex),
        }
    }

    pub fn sync_active(&mut self, options: &mut Options) -> bool {
        if options.providers != Providers::Active {
            return false;
        }
        self.last_active = self.last_active.or(options.last_active);
        // Don't let the first account to finish loading win a race on startup.
        if self.codex.usable(Provider::Codex).is_some()
            && self.claude.usable(Provider::Claude).is_some()
        {
            if self.last_active.is_none() && options.claude_first {
                self.last_active = Some(Provider::Claude);
            }
            self.last_active = Some(self.active_provider());
        }
        let changed = options.last_active != self.last_active;
        options.last_active = self.last_active;
        changed
    }

    fn select(&mut self, mode: Providers) -> bool {
        if self.mode == mode {
            return false;
        }
        self.mode = mode;
        self.last_check = None;
        // A request already in flight can finish. Discard its result and
        // reload on re-enable rather than treating time hidden as activity.
        let hidden = match mode {
            Providers::Codex => Some((
                &mut self.claude,
                &mut self.last_claude,
                &mut self.manual_claude,
            )),
            Providers::Claude => Some((
                &mut self.codex,
                &mut self.last_codex,
                &mut self.manual_codex,
            )),
            _ => None,
        };
        if let Some((reading, last, manual)) = hidden {
            *manual = ManualCheck::Idle;
            *last = None;
            reading.usage = None;
            reading.local = false;
            reading.stale = false;
        }
        true
    }

    fn accept(
        &mut self,
        provider: Provider,
        usage: Usage,
        local: bool,
        stale: bool,
        now: i64,
    ) -> bool {
        let current = match provider {
            Provider::Codex => &mut self.codex,
            Provider::Claude => &mut self.claude,
        };
        if stale && current.fresh_local(provider, now) {
            return false;
        }
        if let Some(before) = &mut current.usage {
            // A local observation can arrive while the account request is
            // in flight. On a tie, only fill gaps from the same snapshot.
            if usage.updated_at < before.updated_at {
                return false;
            }
            if usage.updated_at == before.updated_at {
                if !local
                    && !stale
                    && before.weekly == usage.weekly
                    && before.five_hour == usage.five_hour
                    && before.credits.is_none()
                    && usage.credits.is_some()
                {
                    before.credits = usage.credits;
                    current.stale = false;
                    return true;
                }
                if local || current.local || (usage == *before && stale == current.stale) {
                    return false;
                }
            }
            if !current.stale
                && !stale
                && consumed(before, &usage, now)
                && usage.updated_at >= self.last_activity_at
            {
                self.last_active = Some(provider);
                self.last_activity_at = usage.updated_at;
            }
        }
        current.usage = Some(usage);
        current.local = local;
        current.stale = stale;
        true
    }

    fn receive(&mut self, update: Update, now: i64) {
        match update {
            Update::Codex(result) => {
                self.manual_codex.finish();
                self.codex.busy = false;
                if let Err(Some(seconds)) = result {
                    self.codex_retry_at =
                        now.saturating_add(i64::try_from(seconds).unwrap_or(i64::MAX));
                    self.manual_codex = ManualCheck::Idle;
                }
                if self.last_codex.is_none() {
                    self.last_check = None;
                    return;
                }
                if let Ok(usage) = result {
                    if self
                        .codex
                        .usage
                        .as_ref()
                        .is_none_or(|u| u.updated_at <= usage.updated_at)
                    {
                        self.banked.account(&usage, now);
                    } else {
                        self.banked.failed(now);
                    }
                    self.accept(Provider::Codex, usage, false, false, now);
                } else {
                    self.banked.failed(now);
                    if !self.codex.fresh_local(Provider::Codex, now) {
                        self.codex.stale = true;
                    }
                }
            }
            Update::Claude(result) => {
                self.manual_claude.finish();
                self.claude.busy = false;
                if self.last_claude.is_none() {
                    self.last_check = None;
                    return;
                }
                if let Some(reading) = result {
                    self.accept(Provider::Claude, reading.usage, false, reading.stale, now);
                } else if !self.claude.fresh_local(Provider::Claude, now) {
                    self.claude = Reading::default();
                }
            }
        }
    }

    fn expire(&mut self, now: i64) -> bool {
        let mut changed = self.codex.expire(now);
        changed |= self.claude.expire(now);
        changed
    }

    fn online_due(&self, provider: Provider, options: Options, now: i64, checked: bool) -> bool {
        let (manual, last, interval) = match provider {
            Provider::Codex
                if self.mode == Providers::Claude
                    || now < self.codex_retry_at
                    || self.banked.running() =>
            {
                return false
            }
            Provider::Claude if self.mode == Providers::Codex => return false,
            Provider::Codex => (self.manual_codex, self.last_codex, options.refresh),
            // ClaudeClient gates actual requests at five minutes and owns
            // its retry deadlines. Give it a chance to recheck login state.
            Provider::Claude => (self.manual_claude, self.last_claude, 15),
        };
        let reading = self.reading(provider);
        !reading.busy
            && (manual == ManualCheck::Queued
                || (provider == Provider::Codex && self.banked.due(now))
                || (checked
                    && !reading.complete_local(provider, options, now)
                    && last.is_none_or(|t| t.elapsed() >= Duration::from_secs(interval))))
    }

    pub fn refreshing(&self) -> bool {
        self.manual_codex != ManualCheck::Idle || self.manual_claude != ManualCheck::Idle
    }

    fn queue_refresh(&mut self) {
        if self.refreshing() {
            return;
        }
        if self.mode != Providers::Claude {
            self.manual_codex = ManualCheck::Queued;
        }
        if self.mode != Providers::Codex {
            self.manual_claude = ManualCheck::Queued;
        }
    }

    pub fn tick(&mut self, manual: bool, options: Options) -> bool {
        let mut changed = self.select(options.providers);
        if manual {
            self.queue_refresh();
        }
        let now = now_unix();
        self.banked.configure(options, now);
        let redeeming = self.banked.running();
        if let Some(delay) = self.banked.poll(now) {
            self.codex_retry_at = now.saturating_add(i64::try_from(delay).unwrap_or(i64::MAX));
        }
        // Deliver a completed redemption even when the next poll is delayed.
        changed |= redeeming && !self.banked.running();
        let mut checked = false;
        match self.local_rx.try_recv() {
            Ok(readings) => {
                self.local_busy = false;
                if readings.mode == self.mode {
                    checked = true;
                    if let Some(usage) = readings.codex {
                        changed |= self.accept(Provider::Codex, usage, true, false, now);
                    }
                    if let Some(usage) = readings.claude {
                        changed |= self.accept(Provider::Claude, usage, true, false, now);
                    }
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => checked = true,
            Err(mpsc::TryRecvError::Empty) => {}
        }
        while let Ok(update) = self.rx.try_recv() {
            changed = true;
            self.receive(update, now);
        }
        changed |= self.expire(now);
        if !self.local_busy
            && self
                .last_check
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(1400))
        {
            self.last_check = Some(Instant::now());
            self.local_busy = self
                .local_tx
                .send((self.mode, self.codex.usage.clone()))
                .is_ok();
        }
        if now < self.codex_retry_at {
            self.manual_codex = ManualCheck::Idle;
        }
        if self.online_due(Provider::Codex, options, now, checked) {
            self.manual_codex.start();
            self.last_codex = Some(Instant::now());
            self.codex.busy = true;
            changed = true;
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Update::Codex(codex::fetch_for_taskbar()));
            });
        }
        if self.online_due(Provider::Claude, options, now, checked) {
            let manual = self.manual_claude.start();
            self.last_claude = Some(Instant::now());
            self.claude.busy = true;
            changed = true;
            let tx = self.tx.clone();
            let client = self.client.clone();
            std::thread::spawn(move || {
                let mut client = client.lock().unwrap_or_else(|error| error.into_inner());
                let result = client.read(manual, || {});
                let _ = tx.send(Update::Claude(result));
            });
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(at: i64, used: f64) -> Usage {
        Usage::from_windows(
            at,
            None,
            Some(LimitWindow {
                used_percent: used,
                window_minutes: crate::model::WEEKLY_MINUTES,
                resets_at: Some(10_000),
            }),
        )
    }

    fn claude(usage: Usage) -> Update {
        Update::Claude(Some(ClaudeReading {
            usage,
            stale: false,
            status: None,
        }))
    }

    #[test]
    fn only_a_direct_codex_check_can_process_an_expiring_reset() {
        let mut feed = Feed::new();
        let mut opts = Options {
            auto_use: true,
            lead_minutes: 1,
            ..Options::defaults()
        };
        feed.banked.configure(opts, 100);
        let mut local = sample(100, 60.);
        local.credits = Some(Credits::Balance(29.));
        feed.accept(Provider::Codex, local, true, false, 100);
        assert!(feed.banked.latest().is_none());
        assert!(feed.online_due(Provider::Codex, opts, 100, false));
        feed.codex_retry_at = 130;
        assert!(!feed.online_due(Provider::Codex, opts, 129, true));
        assert!(feed.online_due(Provider::Codex, opts, 130, true));
        feed.banked.failed(130);
        assert!(!feed.online_due(Provider::Codex, opts, 132, true));
        opts.auto_use = false;
        feed.banked.configure(opts, 140);
        assert!(!feed.online_due(Provider::Codex, opts, 145, true));
    }

    #[test]
    fn local_first_poll_suppresses_network_until_stale_or_manual() {
        let mut feed = Feed::new();
        let opts = Options::defaults();
        let now = now_unix();
        let mut usage = sample(now, 45.);
        usage.weekly.as_mut().unwrap().resets_at = Some(now + 10_000);
        usage.credits = Some(Credits::Balance(33.5));
        let mut claude = usage.clone();
        claude.credits = None;
        claude.five_hour = Some(LimitWindow {
            used_percent: 9.,
            window_minutes: 300,
            resets_at: Some(now + 500),
        });
        let (results, inbox) = mpsc::channel();
        feed.local_rx = inbox;
        feed.local_busy = true;
        feed.last_check = Some(Instant::now());
        assert!(!feed.tick(false, opts));
        assert!(feed.last_codex.is_none() && feed.last_claude.is_none());
        results
            .send(LocalReadings {
                mode: Providers::Both,
                codex: Some(usage.clone()),
                claude: Some(claude.clone()),
            })
            .unwrap();
        assert!(feed.tick(false, opts));
        assert!(feed.last_codex.is_none() && feed.last_claude.is_none());
        assert!(!feed.accept(Provider::Claude, claude, true, false, now));
        assert!(!feed.accept(Provider::Codex, usage, true, false, now));
        for (provider, ttl) in [(Provider::Codex, 181), (Provider::Claude, 300)] {
            assert!(!feed.online_due(provider, opts, now + ttl - 1, true));
            assert!(feed.online_due(provider, opts, now + ttl, true));
        }
        feed.queue_refresh();
        assert!(feed.online_due(Provider::Codex, opts, now, false));
        assert!(feed.online_due(Provider::Claude, opts, now, false));
    }

    #[test]
    fn partial_or_expired_local_data_requests_fallback_without_faking_a_balance() {
        let mut feed = Feed::new();
        let opts = Options::defaults();
        assert!(feed.accept(Provider::Codex, sample(100, 100.), true, false, 100));
        assert!(feed.online_due(Provider::Codex, opts, 100, true));
        assert!(feed.codex.usage.as_ref().unwrap().credits.is_none());
        let alerts_only = Options {
            credits: false,
            history: false,
            ..opts
        };
        assert!(feed.online_due(Provider::Codex, alerts_only, 100, true));
        assert!(!feed.online_due(
            Provider::Codex,
            Options {
                credit_alert: false,
                ..alerts_only
            },
            100,
            true
        ));
        let mut full = sample(100, 100.);
        full.credits = Some(Credits::Balance(45.));
        assert!(feed.accept(Provider::Codex, full, false, false, 100));
        assert!(!feed.online_due(Provider::Codex, opts, 100, true));
        let mut claude = sample(100, 80.);
        claude.five_hour = Some(LimitWindow {
            used_percent: 10.,
            window_minutes: 300,
            resets_at: Some(102),
        });
        assert!(feed.accept(Provider::Claude, claude, true, false, 100));
        assert!(!feed.online_due(Provider::Claude, opts, 101, true));
        assert!(feed.expire(102));
        assert!(feed.online_due(Provider::Claude, opts, 102, true));
        assert!(feed.claude.usage.as_ref().unwrap().weekly.is_some());
    }

    #[test]
    fn local_updates_survive_late_responses_and_manual_clicks_respect_cooldown() {
        let mut feed = Feed::new();
        let opts = Options::defaults();
        feed.select(Providers::Codex);
        feed.last_codex = Some(Instant::now());
        feed.codex.busy = true;
        feed.queue_refresh();
        assert!(feed.manual_codex.start());
        feed.accept(Provider::Codex, sample(104, 40.), true, false, 104);
        assert!(feed.codex.busy && feed.refreshing());
        feed.receive(Update::Codex(Ok(sample(100, 30.))), 105);
        assert_eq!(feed.codex.usage, Some(sample(104, 40.)));
        assert!(!feed.refreshing());
        feed.queue_refresh();
        feed.receive(Update::Codex(Err(Some(600))), 110);
        assert!(!feed.refreshing() && !feed.codex.stale);
        feed.accept(Provider::Codex, sample(115, 81.), true, false, 115);
        assert_eq!(feed.last_active, Some(Provider::Codex));
        assert_eq!(feed.last_activity_at, 115);
        feed.select(Providers::Claude);
        feed.select(Providers::Codex);
        feed.queue_refresh();
        assert!(!feed.online_due(Provider::Codex, opts, 709, true));
        assert!(feed.online_due(Provider::Codex, opts, 710, true));
    }

    #[test]
    fn manual_refresh_waits_for_its_own_providers_including_failures() {
        let mut feed = Feed::new();
        feed.codex.busy = true;
        feed.last_codex = Some(Instant::now());
        feed.last_claude = Some(Instant::now());
        feed.queue_refresh();
        assert!(feed.manual_claude.start());
        feed.receive(Update::Codex(Ok(sample(100, 20.))), 100);
        assert!(
            feed.manual_codex.start(),
            "older poll cannot satisfy a queued click"
        );
        feed.receive(Update::Claude(None), 100);
        feed.queue_refresh();
        assert!(
            feed.manual_claude == ManualCheck::Idle,
            "ignore double click"
        );
        assert!(feed.refreshing());
        feed.receive(Update::Codex(Err(None)), 120);
        assert!(!feed.refreshing());
        feed.select(Providers::Claude);
        feed.queue_refresh();
        assert!(!feed.manual_codex.start());
        assert!(feed.manual_claude.start());
        feed.select(Providers::Codex);
        assert!(!feed.refreshing());
    }

    #[test]
    fn active_follows_consumption_and_keeps_one_tile_after_idle() {
        let mut feed = Feed::new();
        feed.last_codex = Some(Instant::now());
        feed.last_claude = Some(Instant::now());
        let both = vec![Provider::Codex, Provider::Claude];
        assert_eq!(feed.visible(Providers::Active), [Provider::Codex]);
        feed.receive(Update::Codex(Ok(sample(100, 20.))), 100);
        assert_eq!(feed.visible(Providers::Active), [Provider::Codex]);
        feed.receive(claude(sample(100, 86.)), 100);
        assert_eq!(feed.visible(Providers::Active), [Provider::Codex]);
        feed.receive(claude(sample(110, 87.)), 110);
        assert_eq!(feed.visible(Providers::Active), [Provider::Claude]);
        feed.receive(Update::Codex(Ok(sample(120, 21.))), 120);
        assert_eq!(feed.visible(Providers::Active), [Provider::Codex]);
        assert_eq!(feed.visible(Providers::Both), both);
        feed.receive(claude(sample(115, 88.)), 125);
        assert_eq!(feed.visible(Providers::Active), [Provider::Codex]);
        feed.receive(claude(sample(1700, 88.)), 1700);
        feed.receive(Update::Codex(Ok(sample(1700, 21.))), 1700);
        assert!(!feed.expire(120 + FRESH_SECONDS + 1));
        assert_eq!(feed.visible(Providers::Active), [Provider::Codex]);
        feed.receive(claude(sample(2000, 90.)), 2000);
        assert!(feed.expire(2000 + FRESH_SECONDS + 1));
        assert!(feed.codex.stale && feed.claude.stale);
        assert_eq!(feed.visible(Providers::Active), [Provider::Claude]);
        assert!(feed.expire(10_001));
        assert_eq!(feed.visible(Providers::Active), [Provider::Claude]);
    }

    #[test]
    fn active_restores_the_saved_provider_until_use_or_exhaustion_switches_it() {
        let mut opts = Options {
            providers: Providers::Active,
            last_active: Some(Provider::Claude),
            ..Options::defaults()
        };
        let mut feed = Feed::new();
        assert!(!feed.sync_active(&mut opts));
        assert_eq!(feed.visible(Providers::Active), [Provider::Claude]);
        feed.accept(Provider::Codex, sample(100, 24.), false, false, 100);
        assert!(!feed.sync_active(&mut opts));
        assert_eq!(feed.visible(Providers::Active), [Provider::Claude]);
        feed.accept(Provider::Claude, sample(101, 99.), false, false, 101);
        assert!(!feed.sync_active(&mut opts));
        feed.accept(Provider::Claude, sample(102, 100.), false, false, 102);
        assert!(feed.sync_active(&mut opts));
        assert_eq!(opts.last_active, Some(Provider::Codex));
        assert_eq!(feed.visible(Providers::Active), [Provider::Codex]);
        assert_eq!(feed.visible(Providers::Claude), [Provider::Claude]);
        assert!(!feed.sync_active(&mut opts));

        let mut restarted = Feed::new();
        assert!(!restarted.sync_active(&mut opts));
        assert_eq!(restarted.visible(Providers::Active), [Provider::Codex]);
        restarted.accept(Provider::Claude, sample(110, 0.), false, false, 110);
        assert!(!restarted.sync_active(&mut opts));
        assert_eq!(restarted.visible(Providers::Active), [Provider::Codex]);
        restarted.accept(Provider::Claude, sample(120, 3.), false, false, 120);
        assert!(restarted.sync_active(&mut opts));
        assert_eq!(opts.last_active, Some(Provider::Claude));
    }

    #[test]
    fn active_keeps_codex_eligible_when_credits_can_cover_a_limit() {
        let mut feed = Feed::new();
        feed.accept(Provider::Claude, sample(100, 12.), false, false, 100);
        let mut usage = sample(100, 100.);
        for (credits, selected) in [
            (None, Provider::Claude),
            (Some(Credits::Balance(0.)), Provider::Claude),
            (Some(Credits::Balance(0.01)), Provider::Codex),
            (Some(Credits::Unlimited), Provider::Codex),
        ] {
            usage.credits = credits;
            feed.codex.usage = Some(usage.clone());
            assert_eq!(feed.visible(Providers::Active), [selected]);
        }
    }

    #[test]
    fn active_ignores_resets_and_stale_readings_but_counts_credit_spending() {
        let mut old = sample(100, 40.);
        let mut new = sample(120, 42.);
        assert!(!consumed(&old, &new, 2000));
        new.weekly.as_mut().unwrap().resets_at = Some(20_000);
        assert!(!consumed(&old, &new, 120));
        new = sample(120, 0.);
        assert!(!consumed(&old, &new, 120));
        old.credits = Some(Credits::Balance(20.1));
        new = sample(120, 40.);
        new.credits = Some(Credits::Balance(20.));
        assert!(consumed(&old, &new, 120));
    }

    #[test]
    fn explicit_selection_drops_hidden_results_and_reloads_on_reenable() {
        let mut feed = Feed::new();
        feed.last_claude = Some(Instant::now());
        feed.claude.busy = true;
        feed.select(Providers::Codex);
        assert_eq!(feed.visible(Providers::Codex), [Provider::Codex]);
        feed.receive(claude(sample(100, 21.)), 100);
        assert!(!feed.claude.busy);
        assert!(feed.claude.usage.is_none());
        feed.select(Providers::Claude);
        assert_eq!(feed.visible(Providers::Claude), [Provider::Claude]);
        assert!(feed.last_claude.is_none());
        assert!(feed.last_check.is_none());
    }

    #[test]
    fn expired_limits_fall_back_without_turning_missing_data_into_zero() {
        let window = |end| LimitWindow {
            used_percent: 100.,
            window_minutes: 300,
            resets_at: Some(end),
        };
        let usage = Usage::from_windows(100, Some(window(200)), Some(window(5000)));
        let mut reading = Reading {
            usage: Some(usage),
            ..Reading::default()
        };
        assert_eq!(
            reading
                .window(IconMetric::FiveHour)
                .unwrap()
                .0
                .remaining_percent(),
            0
        );
        assert!(reading.expire(200));
        assert!(reading.window(IconMetric::FiveHour).unwrap().1);
        assert!(!reading.stale);
        assert!(reading.expire(1901));
        assert!(reading.stale);
        assert!(reading.expire(5000));
        assert_eq!(reading.window(IconMetric::Weekly), None);
    }
}
