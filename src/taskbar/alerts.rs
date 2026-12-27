//! Edge-triggered local notices. No notification is generated for the first
//! sample, a settings change, or a stale account reading.
use super::data::{Feed, Provider, Providers, Reading};
use super::options::{Chime, Options};
use crate::settings::IconMetric;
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
pub struct Alerts([Option<Sample>; 2]);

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
        if self.weekly != next.weekly {
            return None;
        }
        if self.end != next.end || next.used < self.used {
            return (options.reset_alert
                && next.used < self.used
                && (self.end != next.end || self.used >= 100.))
                .then(|| "Allowance restored".into());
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
    pub fn observe(&mut self, feed: &Feed, options: Options) -> Option<String> {
        let mut lines = vec![];
        for (slot, provider) in self.0.iter_mut().zip([Provider::Codex, Provider::Claude]) {
            let reading = feed.reading(provider);
            let Some(next) = Sample::from(reading, options.metric(provider)) else {
                if reading.stale || reading.usage.is_none() {
                    *slot = None;
                }
                continue;
            };
            if let Some(alert) = slot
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

fn sound_enabled(options: Options, preview: bool) -> bool {
    preview || options.sound
}

/// A hidden shell registration allows native Windows notifications without
/// putting another icon in the notification area. Recreate it after Explorer restarts.
pub fn show(host: HWND, options: Options, preview: bool, text: &str) -> bool {
    notify(host, options, preview, false, text)
}

pub fn claude_reminder(host: HWND, options: Options, expiry: i64, now: i64) -> bool {
    let end = crate::timefmt::format_date_time(expiry, now);
    notify(
        host,
        options,
        false,
        true,
        &format!(
            "Your saved Claude reset expires {end}. Click to open Usage and confirm in Claude."
        ),
    )
}

fn notify(host: HWND, options: Options, preview: bool, reminder: bool, text: &str) -> bool {
    // SAFETY: the host owns this ID, LoadIconW returns a shared resource, and
    // all strings are copied into the fixed-size notification data.
    unsafe {
        let mut state = 0;
        if !preview
            && options.quiet
            && SHQueryUserNotificationState(&mut state) == 0
            && state != QUNS_ACCEPTS_NOTIFICATIONS
        {
            return false;
        }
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
        assert!(alerts.observe(&feed, opts).is_none());
        feed.claude.usage = Some(sample(100.));
        feed.sync_active(&mut opts);
        assert_eq!(feed.visible(opts.providers), [Provider::Codex]);
        assert_eq!(
            alerts.observe(&feed, opts).as_deref(),
            Some("Claude · Usage limit reached")
        );
        assert!(alerts.observe(&feed, opts).is_none());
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
        assert!(sample(100.).transition(sample(0.), opts).is_some());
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
