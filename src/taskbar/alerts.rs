//! Edge-triggered local notices. No notification is generated for the first
//! sample, a settings change, or a stale account reading.
use super::data::{Feed, Provider, Providers, Reading};
use super::options::{Chime, Options};
use crate::model::{Credits, LimitWindow, Usage};
use crate::resets::REDEMPTION_QUIET_SECONDS;
use crate::settings::IconMetric;
use crate::timefmt::{format_clock, format_date_time};
use crate::tray::{copy_text, tray_data};
use crate::win::APP_ICON_RESOURCE;
use windows_sys::w;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Media::Audio::{
    PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT, SND_SYSTEM,
};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    SHQueryUserNotificationState, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_STATE,
    NIF_TIP, NIIF_INFO, NIIF_NOSOUND, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIS_HIDDEN,
    QUNS_ACCEPTS_NOTIFICATIONS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{LoadIconW, MB_ICONEXCLAMATION, WM_APP};

pub const WM_NOTIFICATION: u32 = WM_APP + 31;
pub const CLAUDE_REMINDER_ID: u32 = 2;

#[derive(Default)]
pub struct Alerts([ProviderAlerts; 2]);

#[derive(Default)]
struct ProviderAlerts {
    threshold: Option<Sample>,
    weekly: Allowance,
    five_hour: Allowance,
    balance: Option<f64>,
    plan: Option<String>,
}

#[derive(Default)]
struct Allowance {
    remaining: Option<i32>,
    redeemed_until: Option<i64>,
}

impl Allowance {
    fn increase(&mut self, window: Option<&LimitWindow>, now: i64) -> Option<i32> {
        // Expired windows briefly disappear before the provider reports the
        // new allowance. Keep the previous value across that gap.
        let remaining = window?.remaining_percent();
        let previous = self.remaining.replace(remaining);
        let covered = self.redeemed_until.is_some_and(|end| now <= end);
        if remaining == 100 || !covered {
            self.redeemed_until = None;
        }
        (remaining > previous? && !covered).then_some(remaining)
    }
}

impl ProviderAlerts {
    fn redeemed(&mut self, now: i64, confirmed: bool) {
        for window in [&mut self.weekly, &mut self.five_hour] {
            // A confirmed use can precede even the first sample at startup.
            // An inferred use already includes at least one recovered window.
            if confirmed || window.remaining != Some(100) {
                window.redeemed_until = Some(now.saturating_add(REDEMPTION_QUIET_SECONDS));
            }
        }
    }

    fn restored(&mut self, usage: &Usage, now: i64, removed_unexpired: bool) -> Option<String> {
        let weekly = self.weekly.increase(usage.weekly.as_ref(), now);
        let five = self.five_hour.increase(usage.five_hour.as_ref(), now);
        let detail = match (weekly, five) {
            (None, None) => return None,
            (Some(w), Some(h)) if w == h => format!("Weekly and 5-hour · {w}% remaining"),
            (Some(w), Some(h)) => format!("Weekly {w}% · 5-hour {h}% remaining"),
            (Some(w), None) => format!("Weekly · {w}% remaining"),
            (None, Some(h)) => format!("5-hour · {h}% remaining"),
        };
        let event = if removed_unexpired {
            self.redeemed(now, false);
            "Banked reset used"
        } else if weekly == Some(100) || five == Some(100) {
            "Limit reset"
        } else {
            "Allowance restored"
        };
        Some(format!("{event} · {detail}"))
    }

    fn credits_added(&mut self, credits: Option<Credits>) -> Option<String> {
        let Credits::Balance(balance) = credits? else {
            self.balance = None;
            return None;
        };
        let previous = self.balance.replace(balance)?;
        (balance > previous).then(|| {
            format!(
                "Credits added · +{} · {} available",
                Credits::Balance(balance - previous).label(false),
                Credits::Balance(balance).label(false)
            )
        })
    }
}

#[derive(Clone, Copy)]
struct Sample {
    weekly: bool,
    end: Option<i64>,
    used: f64,
}

impl Sample {
    fn from(reading: &Reading, metric: IconMetric) -> Option<Self> {
        if reading.stale {
            return None;
        }
        let (window, weekly) = reading.window(metric)?;
        Some(Self {
            weekly,
            end: window.resets_at,
            used: window.used_percent,
        })
    }
    fn transition(self, next: Self, options: Options) -> Option<String> {
        if self.weekly != next.weekly || self.end != next.end || next.used < self.used {
            return None;
        }
        if next.used >= 100. && self.used < 100. && options.exhausted {
            return Some("Usage limit reached".into());
        }
        for (threshold, label) in [(options.critical, "Critical"), (options.low, "Low")] {
            let cutoff = 100. - f64::from(threshold);
            if threshold > 0 && self.used < cutoff && next.used >= cutoff {
                let period = if self.weekly { "weekly" } else { "5-hour" };
                return Some(format!(
                    "{label} · {:.0}% of {period} allowance remaining",
                    100. - next.used
                ));
            }
        }
        None
    }
}

impl Alerts {
    pub fn observe(&mut self, feed: &mut Feed, options: Options, now: i64) -> Option<String> {
        let notices = feed.banked.take_notices();
        let mut lines = notices.lines;
        for (slot, provider) in self.0.iter_mut().zip([Provider::Codex, Provider::Claude]) {
            let codex = provider == Provider::Codex;
            if (codex && options.providers == Providers::Claude)
                || (!codex && options.providers == Providers::Codex)
            {
                *slot = ProviderAlerts::default();
                continue;
            }
            if codex && notices.redeemed {
                slot.redeemed(now, true);
            }
            let reading = feed.reading(provider);
            let Some(usage) = reading.usage.as_ref().filter(|_| !reading.stale) else {
                slot.threshold = None;
                continue;
            };
            if let Some(plan) = &usage.plan_type {
                if slot
                    .plan
                    .as_ref()
                    .is_some_and(|old| !old.eq_ignore_ascii_case(plan))
                {
                    *slot = ProviderAlerts::default();
                }
                slot.plan.clone_from(&usage.plan_type);
            }
            // Keep both windows independent of the tile selection and wait
            // for an in-flight auto-use result before announcing a recovery.
            if !codex || !feed.banked.running() {
                if let Some(alert) = slot
                    .restored(usage, now, codex && notices.removed_unexpired)
                    .filter(|_| options.reset_alert)
                {
                    lines.push(format!("{} · {alert}", provider.name()));
                }
            }
            if codex {
                if let Some(alert) = slot
                    .credits_added(usage.credits)
                    .filter(|_| options.credit_alert)
                {
                    lines.push(format!("Codex · {alert}"));
                }
            }
            let Some(next) = Sample::from(reading, options.metric(provider)) else {
                continue;
            };
            if let Some(alert) = slot
                .threshold
                .replace(next)
                .and_then(|before| before.transition(next, options))
            {
                // Active can switch away on the very sample that hits the limit.
                if (options.providers == Providers::Active && next.used >= 100.)
                    || feed.visible(options.providers).contains(&provider)
                {
                    lines.push(format!("{} · {alert}", provider.name()));
                }
            }
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

/// Observation advances the usage baseline even while Windows is busy. Keep
/// the resulting events until the shell accepts a single catch-up banner.
#[derive(Default)]
pub struct Pending {
    lines: Vec<(i64, String)>,
    omitted: usize,
    retry_at: i64,
}

impl Pending {
    pub fn push(&mut self, now: i64, notice: &str) {
        // Keep the newest batch first, preserving order within each reading.
        for line in notice.lines().rev() {
            if self.lines.len() == 8 {
                self.lines.pop();
                self.omitted += 1;
            }
            self.lines.insert(0, (now, line.to_owned()));
        }
    }

    pub fn deliver(&mut self, host: HWND, options: Options, now: i64) -> bool {
        self.flush(options, now, windows_ready, |reminder, text| {
            notify(host, options, false, reminder, text)
        })
    }

    fn flush(
        &mut self,
        options: Options,
        now: i64,
        ready: impl FnOnce() -> bool,
        send: impl FnOnce(bool, &str) -> bool,
    ) -> bool {
        // The saved reminder is already pending. Recheck its expiry and keep
        // its click action even when ordinary alerts share the same banner.
        let reminder = options
            .claude_reminder
            .filter(|r| now >= r.at() && now < r.expiry);
        if (self.lines.is_empty() && reminder.is_none())
            || now < self.retry_at
            || (options.quiet && !ready())
        {
            return false;
        }
        let mut text = String::new();
        if let Some(r) = reminder {
            let end = format_date_time(r.expiry, now);
            text = format!(
                "Your saved Claude reset expires {end}. Click to open Usage and confirm in Claude."
            );
        }
        let mut remaining = self.lines.len() + self.omitted;
        for (at, line) in &self.lines {
            let previous = text.len();
            if !text.is_empty() {
                text.push('\n');
            }
            if *at < now {
                text.push_str(&format_clock(*at));
                text.push_str(" · ");
            }
            text.push_str(line);
            // szInfo holds 255 UTF-16 units plus the terminator. Reserve
            // space for a count instead of clipping a provider's message.
            let reserve = if remaining > 1 { 32 } else { 0 };
            if text.encode_utf16().count() + reserve > 255 {
                text.truncate(previous);
                break;
            }
            remaining -= 1;
        }
        if remaining > 0 {
            text.push_str(&format!("\n+{remaining} more"));
        }
        if !send(reminder.is_some(), &text) {
            self.retry_at = now + 5;
            return false;
        }
        *self = Self::default();
        true
    }
}

fn windows_ready() -> bool {
    let mut state = 0;
    // SAFETY: state is valid for the duration of the shell query.
    unsafe { SHQueryUserNotificationState(&mut state) != 0 || state == QUNS_ACCEPTS_NOTIFICATIONS }
}

fn sound_enabled(options: Options, preview: bool) -> bool {
    preview || options.sound
}

pub fn preview(host: HWND, options: Options) -> bool {
    notify(
        host,
        options,
        true,
        false,
        "This is how Codex and Claude usage alerts will appear.",
    )
}

/// A hidden shell registration allows native Windows notifications without
/// putting another icon in the notification area. Recreate it after Explorer restarts.
fn notify(host: HWND, options: Options, preview: bool, reminder: bool, text: &str) -> bool {
    // SAFETY: the host owns this ID, LoadIconW returns a shared resource, and
    // all strings are copied into the fixed-size notification data.
    unsafe {
        let mut info = tray_data(host);
        if reminder {
            info.uID = CLAUDE_REMINDER_ID;
        }
        info.uFlags = NIF_INFO;
        // Play the selected system notification sound once, independently of
        // whether the shell itself would add a chime to this banner.
        info.dwInfoFlags = NIIF_INFO | NIIF_NOSOUND;
        copy_text(
            &mut info.szInfoTitle,
            if preview {
                "Usage monitor · Test alert"
            } else if reminder {
                "Claude · Reset reminder"
            } else {
                "Usage monitor"
            },
        );
        copy_text(&mut info.szInfo, text);
        if Shell_NotifyIconW(NIM_MODIFY, &info) == 0 {
            let mut icon = tray_data(host);
            icon.uID = info.uID;
            icon.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_STATE;
            icon.uCallbackMessage = WM_NOTIFICATION;
            copy_text(&mut icon.szTip, "Codex and Claude usage");
            icon.dwStateMask = NIS_HIDDEN;
            icon.dwState = NIS_HIDDEN;
            icon.hIcon = LoadIconW(GetModuleHandleW(std::ptr::null()), APP_ICON_RESOURCE);
            if Shell_NotifyIconW(NIM_ADD, &icon) == 0 || Shell_NotifyIconW(NIM_MODIFY, &info) == 0 {
                return false;
            }
        }
        if sound_enabled(options, preview) {
            let alias = match options.chime {
                Chime::BatTray => None,
                Chime::Notify => Some(w!("Notification.Default")),
                Chime::Message => Some(w!("Notification.IM")),
            };
            if alias.is_none_or(|name| {
                PlaySoundW(
                    name,
                    std::ptr::null_mut(),
                    SND_ALIAS | SND_ASYNC | SND_NODEFAULT | SND_SYSTEM,
                ) == 0
            }) {
                MessageBeep(MB_ICONEXCLAMATION);
            }
        }
        true
    }
}

pub fn remove(host: HWND) {
    // SAFETY: removal applies only to this hidden host's own registration.
    unsafe {
        let mut icon = tray_data(host);
        Shell_NotifyIconW(NIM_DELETE, &icon);
        icon.uID = CLAUDE_REMINDER_ID;
        Shell_NotifyIconW(NIM_DELETE, &icon);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FIVE_HOUR_MINUTES, WEEKLY_MINUTES};

    fn usage(weekly: i32, five_hour: i32) -> Usage {
        let window = |left, minutes| {
            Some(LimitWindow {
                used_percent: f64::from(100 - left),
                window_minutes: minutes,
                resets_at: Some(5000),
            })
        };
        Usage::from_windows(
            100,
            window(five_hour, FIVE_HOUR_MINUTES),
            window(weekly, WEEKLY_MINUTES),
        )
    }

    #[test]
    fn fullscreen_reset_is_delivered_once_on_the_first_ready_tick() {
        let opts = Options::defaults();
        let mut alerts = Alerts::default();
        let mut pending = Pending::default();
        let mut feed = Feed::new();
        feed.codex.usage = Some(usage(88, 60));
        assert!(alerts.observe(&mut feed, opts, 100).is_none());
        feed.codex.usage = Some(usage(100, 60));
        pending.push(101, &alerts.observe(&mut feed, opts, 101).unwrap());
        assert!(!pending.flush(opts, 101, || false, |_, _| panic!("fullscreen")));
        assert!(alerts.observe(&mut feed, opts, 160).is_none());
        assert!(!pending.flush(opts, 160, || false, |_, _| panic!("still busy")));

        // Alt-Tab alone must suffice, with no new provider observation.
        assert!(pending.flush(
            opts,
            161,
            || true,
            |reminder, text| {
                assert!(!reminder);
                assert_eq!(
                    text,
                    format!(
                        "{} · Codex · Limit reset · Weekly · 100% remaining",
                        format_clock(101)
                    )
                );
                true
            }
        ));
        assert!(!pending.flush(opts, 162, || panic!("idle"), |_, _| panic!("duplicate")));
    }

    #[test]
    fn overlapping_events_share_one_banner_and_retry_after_shell_failure() {
        let opts = Options::defaults();
        let mut pending = Pending::default();
        pending.push(100, "Codex · Banked reset used\nCodex · Credits added");
        assert!(!pending.flush(opts, 100, || false, |_, _| panic!("busy")));
        pending.push(110, "Claude · Limit reset");
        assert!(!pending.flush(opts, 110, || true, |_, _| false));
        assert!(!pending.flush(opts, 111, || panic!("backoff"), |_, _| false));
        assert!(pending.flush(
            opts,
            115,
            || true,
            |_, text| {
                assert_eq!(text.lines().count(), 3);
                assert_eq!(text.matches("Banked reset used").count(), 1);
                assert!(text.contains("Claude · Limit reset"));
                assert!(text.contains("Codex · Credits added"));
                true
            }
        ));
        assert!(!pending.flush(opts, 116, || true, |_, _| panic!("duplicate")));
    }

    #[test]
    fn quiet_mode_off_skips_the_busy_check() {
        let mut pending = Pending::default();
        pending.push(100, "Codex · Limit reset");
        let opts = Options {
            quiet: false,
            ..Options::defaults()
        };
        assert!(pending.flush(
            opts,
            100,
            || panic!("quiet mode off"),
            |_, text| {
                assert_eq!(text, "Codex · Limit reset");
                true
            }
        ));
    }

    #[test]
    fn due_reminder_keeps_its_click_action_but_expired_reminders_are_skipped() {
        let reminder = crate::taskbar::options::ClaudeReminder {
            expiry: 200,
            minutes: 1,
        };
        let opts = Options {
            claude_reminder: Some(reminder),
            ..Options::defaults()
        };
        for now in [150, 200] {
            let mut pending = Pending::default();
            assert!(!pending.flush(opts, 139, || panic!("early"), |_, _| false));
            assert!(!pending.flush(opts, 140, || false, |_, _| panic!("busy")));
            pending.push(141, "Codex · Limit reset");
            let sent = pending.flush(
                opts,
                now,
                || true,
                |opens_claude, text| {
                    assert_eq!(opens_claude, now < reminder.expiry);
                    assert_eq!(text.contains("saved Claude reset"), opens_claude);
                    assert!(text.contains("Codex · Limit reset"));
                    true
                },
            );
            assert!(sent);
            assert!(reminder.complete(now, || sent));
        }
    }

    #[test]
    fn long_backlog_fits_the_shell_buffer_and_counts_older_alerts() {
        let mut pending = Pending::default();
        for i in 0..12 {
            pending.push(100, &format!("Event {i} {}", "🔔".repeat(40)));
        }
        assert!(pending.flush(
            Options::defaults(),
            100,
            || true,
            |_, text| {
                assert!(text.encode_utf16().count() <= 255);
                assert!(text.starts_with("Event 11 "));
                assert!(text.ends_with("\n+10 more"));
                true
            }
        ));
    }

    #[test]
    fn either_window_can_reset_regardless_of_the_tile() {
        let mut feed = Feed::new();
        let mut alerts = Alerts::default();
        let opts = Options {
            codex: IconMetric::Weekly,
            ..Options::defaults()
        };
        feed.codex.usage = Some(usage(100, 100));
        assert!(alerts.observe(&mut feed, opts, 100).is_none());
        feed.codex.usage = Some(usage(99, 99));
        assert!(alerts.observe(&mut feed, opts, 101).is_none());
        feed.codex.usage = Some(usage(99, 100));
        assert_eq!(
            alerts.observe(&mut feed, opts, 102).as_deref(),
            Some("Codex · Limit reset · 5-hour · 100% remaining")
        );
        assert!(alerts.observe(&mut feed, opts, 103).is_none());
        feed.codex.usage = Some(usage(0, 0));
        alerts.observe(&mut feed, opts, 104);
        feed.codex.usage = Some(Usage::from_windows(105, None, None));
        assert!(alerts.observe(&mut feed, opts, 105).is_none());
        feed.codex.usage = Some(usage(100, 100));
        assert_eq!(
            alerts.observe(&mut feed, opts, 106).as_deref(),
            Some("Codex · Limit reset · Weekly and 5-hour · 100% remaining")
        );
    }

    #[test]
    fn partial_recovery_and_full_reset_use_the_reported_percentage() {
        let mut state = ProviderAlerts::default();
        assert!(state.restored(&usage(0, 40), 100, false).is_none());
        assert_eq!(
            state.restored(&usage(99, 39), 101, false).as_deref(),
            Some("Allowance restored · Weekly · 99% remaining")
        );
        assert_eq!(
            state.restored(&usage(100, 39), 102, false).as_deref(),
            Some("Limit reset · Weekly · 100% remaining")
        );
        assert!(state.restored(&usage(100, 39), 103, false).is_none());
    }

    #[test]
    fn credit_gains_are_independent_of_the_tile_and_limit_alert() {
        let mut feed = Feed::new();
        let mut alerts = Alerts::default();
        let opts = Options {
            credits: false,
            history: false,
            reset_alert: false,
            ..Options::defaults()
        };
        let mut sample = usage(70, 99);
        sample.credits = Some(Credits::Balance(10.));
        feed.codex.usage = Some(sample.clone());
        assert!(alerts.observe(&mut feed, opts, 100).is_none());
        for credits in [Some(Credits::Balance(9.)), None, Some(Credits::Balance(9.))] {
            sample.credits = credits;
            feed.codex.usage = Some(sample.clone());
            assert!(alerts.observe(&mut feed, opts, 101).is_none());
        }
        sample = usage(100, 100);
        sample.credits = Some(Credits::Balance(11.25));
        feed.codex.usage = Some(sample.clone());
        feed.codex.stale = true;
        assert!(alerts.observe(&mut feed, opts, 102).is_none());
        feed.codex.stale = false;
        assert_eq!(
            alerts.observe(&mut feed, opts, 103).as_deref(),
            Some("Codex · Credits added · +2.25 · 11.25 available")
        );
        assert!(alerts.observe(&mut feed, opts, 104).is_none());
        sample.credits = Some(Credits::Unlimited);
        feed.codex.usage = Some(sample.clone());
        assert!(alerts.observe(&mut feed, opts, 105).is_none());
        sample.credits = Some(Credits::Balance(90.));
        feed.codex.usage = Some(sample);
        assert!(alerts.observe(&mut feed, opts, 106).is_none());
    }

    #[test]
    fn confirmed_use_at_startup_and_external_use_each_cover_their_recovery() {
        let mut state = ProviderAlerts::default();
        state.redeemed(100, true);
        assert!(state.restored(&usage(0, 30), 101, false).is_none());
        assert!(state.restored(&usage(100, 100), 102, false).is_none());
        assert!(state.restored(&usage(25, 60), 103, false).is_none());
        assert_eq!(
            state.restored(&usage(100, 60), 104, true).as_deref(),
            Some("Banked reset used · Weekly · 100% remaining")
        );
        assert!(state.restored(&usage(100, 100), 105, false).is_none());
    }

    #[test]
    fn disabled_alerts_and_changes_of_plan_do_not_generate_refills() {
        let mut feed = Feed::new();
        let mut alerts = Alerts::default();
        let opts = Options {
            reset_alert: false,
            credit_alert: false,
            ..Options::defaults()
        };
        let mut sample = usage(0, 0);
        sample.plan_type = Some("first".into());
        sample.credits = Some(Credits::Balance(0.));
        feed.codex.usage = Some(sample);
        assert!(alerts.observe(&mut feed, opts, 100).is_none());
        let mut sample = usage(50, 50);
        sample.plan_type = Some("first".into());
        sample.credits = Some(Credits::Balance(1.));
        feed.codex.usage = Some(sample);
        assert!(alerts.observe(&mut feed, opts, 101).is_none());
        assert!(alerts
            .observe(&mut feed, Options::defaults(), 102)
            .is_none());
        let mut sample = usage(100, 100);
        sample.plan_type = Some("second".into());
        sample.credits = Some(Credits::Balance(2.));
        feed.codex.usage = Some(sample);
        assert!(alerts
            .observe(&mut feed, Options::defaults(), 103)
            .is_none());
    }

    #[test]
    fn redemption_covers_staggered_readings_and_rearms_per_window() {
        let mut state = ProviderAlerts::default();
        state.restored(&usage(0, 0), 100, false);
        state.redeemed(101, true);
        assert!(state.restored(&usage(0, 0), 102, false).is_none());
        assert!(state.restored(&usage(99, 0), 103, false).is_none());
        assert!(state.restored(&usage(100, 0), 104, false).is_none());
        assert!(state.restored(&usage(99, 100), 105, false).is_none());
        assert_eq!(
            state.restored(&usage(100, 100), 106, false).as_deref(),
            Some("Limit reset · Weekly · 100% remaining")
        );
        state.restored(&usage(80, 70), 107, false);
        state.redeemed(108, true);
        assert!(state
            .restored(&usage(100, 100), 109 + REDEMPTION_QUIET_SECONDS, false)
            .is_some());
    }

    #[test]
    fn audible_preview_leaves_normal_alert_preferences_alone() {
        for sound in [false, true] {
            let opts = Options {
                sound,
                ..Options::defaults()
            };
            assert!(sound_enabled(opts, true));
            assert_eq!(sound_enabled(opts, false), sound);
        }
    }

    #[test]
    fn low_and_critical_alert_once_each_with_most_urgent_first() {
        let sample = |remaining| Sample {
            weekly: true,
            end: Some(100),
            used: 100. - remaining,
        };
        let opts = Options::defaults();
        let transition = |start, end, opts| sample(start).transition(sample(end), opts);
        assert!(transition(21., 20., opts).unwrap().starts_with("Low"));
        assert!(transition(20., 7., opts).is_none());
        assert!(transition(7., 5., opts).unwrap().starts_with("Critical"));
        assert!(transition(5., 3., opts).is_none());
        assert!(transition(25., 2., opts).unwrap().starts_with("Critical"));
        assert!(transition(25., 2., opts.with_critical(0))
            .unwrap()
            .starts_with("Low"));
        assert!(transition(25., 12., opts.with_low(0)).is_none());
        assert!(transition(25., 10., opts.with_critical(10))
            .unwrap()
            .starts_with("Critical"));
        assert_eq!(
            transition(
                25.,
                0.,
                Options {
                    exhausted: true,
                    ..opts
                }
            )
            .as_deref(),
            Some("Usage limit reached")
        );
    }

    #[test]
    fn active_still_reports_the_limit_when_the_tile_switches_away() {
        let mut feed = Feed::new();
        let mut alerts = Alerts::default();
        let mut opts = Options {
            providers: Providers::Active,
            last_active: Some(Provider::Claude),
            exhausted: true,
            ..Options::defaults()
        };
        let sample = |used_percent| {
            crate::model::Usage::from_windows(
                100,
                None,
                Some(crate::model::LimitWindow {
                    used_percent,
                    window_minutes: crate::model::WEEKLY_MINUTES,
                    resets_at: Some(5000),
                }),
            )
        };
        feed.codex.usage = Some(sample(20.));
        feed.claude.usage = Some(sample(99.));
        feed.sync_active(&mut opts);
        assert_eq!(feed.visible(opts.providers), [Provider::Claude]);
        assert!(alerts.observe(&mut feed, opts, 100).is_none());
        feed.claude.usage = Some(sample(100.));
        feed.sync_active(&mut opts);
        assert_eq!(feed.visible(opts.providers), [Provider::Codex]);
        assert_eq!(
            alerts.observe(&mut feed, opts, 101).as_deref(),
            Some("Claude · Usage limit reached")
        );
        assert!(alerts.observe(&mut feed, opts, 102).is_none());
        feed.claude.usage = Some(sample(0.));
        assert_eq!(feed.visible(opts.providers), [Provider::Codex]);
        assert_eq!(
            alerts.observe(&mut feed, opts, 103).as_deref(),
            Some("Claude · Limit reset · Weekly · 100% remaining")
        );
    }

    #[test]
    fn alerts_require_a_real_transition() {
        let opts = Options {
            low: 10,
            exhausted: true,
            reset_alert: true,
            ..Options::defaults()
        };
        let sample = |used| Sample {
            weekly: true,
            end: Some(100),
            used,
        };
        assert!(sample(89.).transition(sample(90.), opts).is_some());
        assert!(sample(90.).transition(sample(91.), opts).is_none());
        assert!(sample(99.9).transition(sample(100.), opts).is_some());
        assert!(sample(100.).transition(sample(100.), opts).is_none());
        assert!(sample(100.).transition(sample(0.), opts).is_none());
        assert!(sample(0.)
            .transition(
                Sample {
                    weekly: false,
                    ..sample(99.)
                },
                opts
            )
            .is_none());
    }
}
