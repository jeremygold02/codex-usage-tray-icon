//! Taskbar preferences live alongside the tray's files, independently of
//! its settings schema, history, notifications and startup registration.
use std::fmt::Debug;
use std::fs;

use serde_json::{json, Value};

use super::data::{Provider, Providers};
use crate::localtime::{LocalTime, TimeZone};
use crate::paths;
use crate::settings::{ForecastMethod, IconMetric, QuietHoursMode, Settings};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Auto,
    Dark,
    Light,
    Oled,
    LiquidGlass,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Background {
    Clear,
    Tint,
    Solid,
    Black,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Full,
    Compact,
    Text,
    Ring,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Animations {
    On,
    System,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chime {
    BatTray,
    Notify,
    Message,
}

pub const ACCENTS: [u32; 6] = [
    0xFF00_67B8,
    0xFF24_B8EF,
    0xFFA4_8CFF,
    0xFF42_DD84,
    0xFFEB_621C,
    0xFFFF_7181,
];
pub const SCALES: [u32; 3] = [85, 100, 115];
pub const INTERVALS: [u64; 4] = [30, 60, 180, 300];
pub const LOW_LEVELS: [i32; 6] = [0, 5, 10, 15, 20, 25];
pub const CRITICAL_LEVELS: [i32; 6] = [0, 1, 3, 5, 10, 15];

/// An offer's expiry is entered by the user. Claude's weekly and session
/// limits reset on a separate schedule and cannot supply this date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClaudeReminder {
    pub expiry: i64,
    pub minutes: i64,
}

impl ClaudeReminder {
    pub fn at(self) -> i64 {
        self.expiry - self.minutes * 60
    }

    /// Retry a suppressed Windows banner until the offer expires. A PC
    /// waking after expiry should clear the reminder without a late alert.
    pub fn complete(self, now: i64, show: impl FnOnce() -> bool) -> bool {
        now >= self.expiry || (now >= self.at() && show())
    }

    pub fn adjust(self, minutes: i64, zone: &TimeZone) -> Self {
        let time = zone.to_local(self.expiry * 1000);
        let local = LocalTime::from_wall_ms(time.wall_ms() + minutes * 60_000);
        let expiry = if zone.is_invalid(local) {
            self.expiry + minutes * 60
        } else {
            zone.to_utc(local) / 1000
        };
        Self {
            expiry: expiry.clamp(0, 253_402_300_799),
            ..self
        }
    }

    fn decode(value: &Value) -> Option<Self> {
        let expiry = value["expiry"].as_i64()?;
        let minutes = value["minutes"].as_i64()?;
        ((1..=253_402_300_799).contains(&expiry) && (1..=1440).contains(&minutes))
            .then_some(Self { expiry, minutes })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub providers: Providers,
    pub last_active: Option<Provider>,
    pub claude_first: bool,
    pub codex: IconMetric,
    pub claude: IconMetric,
    pub credits: bool,
    pub theme: Theme,
    pub background: Background,
    pub accent: usize,
    pub brand: bool,
    pub style: Style,
    pub scale: u32,
    pub left: bool,
    pub monitor: usize,
    pub inset: i32,
    /// Center in signed desktop pixels. A missing position means docked.
    pub floating: Option<(i32, i32)>,
    pub always_on_top: bool,
    pub tips: bool,
    pub resets: bool,
    pub updated: bool,
    pub refresh: u64,
    pub animations: Animations,
    pub hotkey: bool,
    pub low: i32,
    pub critical: i32,
    pub exhausted: bool,
    pub reset_alert: bool,
    pub banked_alert: bool,
    pub credit_alert: bool,
    pub auto_use: bool,
    pub lead_minutes: i32,
    pub expiry_hours: i32,
    pub claude_reminder: Option<ClaudeReminder>,
    pub quiet: bool,
    pub sound: bool,
    pub chime: Chime,
    pub emails: bool,
    pub history: bool,
    pub estimates: bool,
    pub method: ForecastMethod,
    pub quiet_hours: QuietHoursMode,
    pub auto_check: bool,
    pub auto_install: bool,
}

fn named<T: Copy + Debug>(value: &Value, choices: &[T]) -> T {
    choices
        .iter()
        .copied()
        .find(|choice| value.as_str().is_some_and(|s| s == format!("{choice:?}")))
        .unwrap_or(choices[0])
}

impl Options {
    const FILE: &str = "taskbar.json";

    pub fn metric(self, provider: Provider) -> IconMetric {
        match provider {
            Provider::Codex => self.codex,
            Provider::Claude => self.claude,
        }
    }

    pub fn with_low(mut self, low: i32) -> Self {
        self.low = low;
        if low > 0 && self.critical >= low {
            self.critical = CRITICAL_LEVELS.into_iter().rfind(|n| *n < low).unwrap_or(0);
        }
        self
    }

    pub fn with_critical(mut self, critical: i32) -> Self {
        self.critical = critical;
        if self.low > 0 && self.low <= critical {
            self.low = LOW_LEVELS.into_iter().find(|n| *n > critical).unwrap_or(0);
        }
        self
    }

    fn import_resets(&mut self, old: &Settings) {
        self.auto_use = old.auto_redeem_reset_credits;
        self.lead_minutes = old.auto_redeem_lead_minutes.clamp(1, 120);
        self.expiry_hours = if old.reset_expiry_reminders {
            old.reset_expiry_lead_hours.clamp(1, 72)
        } else {
            0
        };
    }

    pub fn load() -> Self {
        let path = paths::data_file(Self::FILE);
        let saved = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(Value::Null);
        if saved.is_null() {
            // A damaged or unreadable widget file is not a first install.
            // Do not re-enable automatic spending from an old preference.
            if path.try_exists().unwrap_or(true) {
                return Self::defaults();
            }
            // Carry compatible settings across an in-place upgrade once.
            let old = Settings::load();
            let mut migrated = Self::decode(&Value::Null, old.icon_metric);
            if INTERVALS.contains(&old.refresh_seconds) {
                migrated.refresh = old.refresh_seconds;
            }
            migrated.resets = old.show_reset_times;
            migrated.updated = old.show_last_updated;
            migrated.method = old.forecast_method;
            migrated.quiet_hours = old.quiet_hours_mode;
            migrated.import_resets(&old);
            if old.threshold_notifications
                && LOW_LEVELS.contains(&old.low_threshold)
                && CRITICAL_LEVELS.contains(&old.critical_threshold)
            {
                migrated = migrated
                    .with_low(old.low_threshold)
                    .with_critical(old.critical_threshold);
            }
            if migrated.save().is_err() {
                migrated.auto_use = false;
            }
            return migrated;
        }
        let mut options = Self::decode(&saved, IconMetric::Auto);
        if saved.get("providers").is_some_and(Value::is_string) && saved.get("autoUse").is_none() {
            options.import_resets(&Settings::load());
            if options.save().is_err() {
                options.auto_use = false;
            }
        }
        options
    }

    pub fn defaults() -> Self {
        Self::decode(&Value::Null, IconMetric::Auto)
    }

    fn decode(v: &Value, initial: IconMetric) -> Self {
        let threshold = |key: &str, levels: &[i32], fallback| {
            v[key]
                .as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .filter(|n| levels.contains(n))
                .unwrap_or(fallback)
        };
        let low = threshold("low", &LOW_LEVELS, 20);
        let metric = |name: &str| {
            v[name]
                .as_str()
                .map(IconMetric::from_name)
                .unwrap_or(initial)
        };
        Self {
            providers: named(
                &v["providers"],
                &[
                    Providers::Both,
                    Providers::Codex,
                    Providers::Claude,
                    Providers::Active,
                ],
            ),
            last_active: [Provider::Codex, Provider::Claude]
                .into_iter()
                .find(|p| v["lastActive"].as_str() == Some(p.name())),
            claude_first: v["claudeFirst"].as_bool().unwrap_or(false),
            codex: metric("codexLimit"),
            claude: metric("claudeLimit"),
            credits: v["creditsAtZero"].as_bool().unwrap_or(true),
            theme: named(
                &v["theme"],
                &[
                    Theme::Dark,
                    Theme::Auto,
                    Theme::Light,
                    Theme::Oled,
                    Theme::LiquidGlass,
                ],
            ),
            background: named(
                &v["background"],
                &[
                    Background::Solid,
                    Background::Clear,
                    Background::Tint,
                    Background::Black,
                ],
            ),
            accent: v["accent"]
                .as_u64()
                .filter(|&a| a < ACCENTS.len() as u64)
                .unwrap_or(0) as usize,
            brand: v["brand"].as_bool().unwrap_or(true),
            style: named(
                &v["style"],
                &[Style::Full, Style::Compact, Style::Text, Style::Ring],
            ),
            scale: v["scale"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| SCALES.contains(n))
                .unwrap_or(100),
            left: v["left"].as_bool().unwrap_or(false),
            monitor: v["monitor"].as_u64().filter(|n| *n <= 32).unwrap_or(1) as usize,
            inset: v["inset"].as_i64().unwrap_or(0).clamp(0, 100) as i32,
            floating: serde_json::from_value(v["floating"].clone()).ok(),
            always_on_top: v["alwaysOnTop"].as_bool().unwrap_or(true),
            tips: v["hoverTips"].as_bool().unwrap_or(true),
            resets: v["resetTimes"].as_bool().unwrap_or(true),
            updated: v["lastUpdated"].as_bool().unwrap_or(true),
            animations: named(
                &v["animations"],
                &[Animations::On, Animations::System, Animations::Off],
            ),
            refresh: v["refresh"]
                .as_u64()
                .filter(|n| INTERVALS.contains(n))
                .unwrap_or(60),
            hotkey: v["hotkey"].as_bool().unwrap_or(false),
            low,
            critical: threshold("critical", &CRITICAL_LEVELS, 5),
            exhausted: v["exhausted"].as_bool().unwrap_or(false),
            reset_alert: v["resetAlert"].as_bool().unwrap_or(true),
            banked_alert: v["bankedAlert"].as_bool().unwrap_or(true),
            credit_alert: v["creditAlert"].as_bool().unwrap_or(true),
            auto_use: v["autoUse"].as_bool().unwrap_or(false),
            lead_minutes: v["leadMinutes"].as_i64().unwrap_or(5).clamp(1, 120) as i32,
            expiry_hours: v["expiryHours"].as_i64().unwrap_or(0).clamp(0, 72) as i32,
            claude_reminder: ClaudeReminder::decode(&v["claudeReminder"]),
            quiet: v["quiet"].as_bool().unwrap_or(true),
            sound: v["sound"].as_bool().unwrap_or(false),
            chime: named(
                &v["chime"],
                &[Chime::BatTray, Chime::Notify, Chime::Message],
            ),
            emails: v["showEmails"].as_bool().unwrap_or(true),
            history: v["dailyHistory"].as_bool().unwrap_or(true),
            estimates: v["estimates"].as_bool().unwrap_or(true),
            method: named(
                &v["forecast"],
                &[ForecastMethod::LearnedRoutine, ForecastMethod::RecentPace],
            ),
            quiet_hours: named(
                &v["quietHours"],
                &[QuietHoursMode::Automatic, QuietHoursMode::Off],
            ),
            auto_check: v["autoCheck"].as_bool().unwrap_or(true),
            auto_install: v["autoInstall"].as_bool().unwrap_or(true),
        }
        .with_low(low)
    }

    fn encode(self) -> Value {
        let mut saved = json!({
            "providers":format!("{:?}",self.providers), "claudeFirst":self.claude_first,
            "lastActive": self.last_active.map(Provider::name),
            "codexLimit":self.codex.name(), "claudeLimit":self.claude.name(),
            "creditsAtZero":self.credits, "theme":format!("{:?}",self.theme),
            "background":format!("{:?}",self.background), "accent":self.accent, "brand":self.brand,
            "style":format!("{:?}",self.style), "scale":self.scale, "left":self.left,
            "monitor":self.monitor, "inset":self.inset, "hoverTips":self.tips,
            "floating":self.floating, "alwaysOnTop":self.always_on_top,
            "resetTimes":self.resets, "lastUpdated":self.updated,
            "refresh":self.refresh, "animations":format!("{:?}",self.animations),
            "hotkey":self.hotkey, "low":self.low, "critical":self.critical,
            "exhausted":self.exhausted, "quiet":self.quiet,
            "autoUse":self.auto_use, "leadMinutes":self.lead_minutes, "expiryHours":self.expiry_hours,
            "claudeReminder":self.claude_reminder.map(|r| json!({"expiry":r.expiry,"minutes":r.minutes})),
            "sound":self.sound, "chime":format!("{:?}",self.chime), "showEmails":self.emails, "dailyHistory":self.history,
            "estimates":self.estimates, "forecast":self.method.name(), "quietHours":self.quiet_hours.name(),
            "autoCheck":self.auto_check, "autoInstall":self.auto_install
        });
        saved["resetAlert"] = self.reset_alert.into();
        saved["bankedAlert"] = self.banked_alert.into();
        saved["creditAlert"] = self.credit_alert.into();
        saved
    }

    pub fn save(self) -> std::io::Result<()> {
        let path = paths::data_file(Self::FILE);
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("tmp");
        fs::write(&temp, self.encode().to_string())?;
        fs::rename(temp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_reminders_are_local_one_time_offers_and_never_fire_after_expiry() {
        let zone = TimeZone::fixed(-300);
        let r = ClaudeReminder {
            expiry: 1_800_000_000,
            minutes: 1,
        };
        assert_eq!(r.adjust(1440, &zone).expiry, r.expiry + 86400);
        assert_eq!(r.adjust(-1, &zone).expiry, r.at());
        assert!(!r.complete(r.at() - 1, || panic!("too early")));
        assert!(!r.complete(r.at(), || false));
        assert!(r.complete(r.at() + 1, || true));
        assert!(r.complete(r.expiry, || panic!("expired")));
        assert!(ClaudeReminder::decode(&json!({"expiry":123,"minutes":0})).is_none());
        assert_eq!(Options::defaults().claude_reminder, None);
        assert_eq!(Options::defaults().chime, Chime::BatTray);
    }

    #[test]
    fn banked_reset_opt_in_migrates_once_and_respects_the_saved_lead_time() {
        let mut options = Options::defaults();
        assert!(!options.auto_use);
        assert_eq!(options.lead_minutes, 5);
        let mut previous = Settings::default();
        previous.auto_redeem_reset_credits = true;
        previous.auto_redeem_lead_minutes = 1;
        previous.reset_expiry_reminders = true;
        previous.reset_expiry_lead_hours = 24;
        options.import_resets(&previous);
        let loaded = Options::decode(&options.encode(), IconMetric::Auto);
        assert!(loaded.auto_use);
        assert_eq!((loaded.lead_minutes, loaded.expiry_hours), (1, 24));
        assert_eq!(
            Options::decode(&json!({"leadMinutes":900}), IconMetric::Auto).lead_minutes,
            120
        );
        assert_eq!(
            Options::decode(&json!({"leadMinutes":0}), IconMetric::Auto).lead_minutes,
            1
        );
    }

    #[test]
    fn thresholds_stay_ordered_but_can_be_disabled_independently() {
        let opts = Options::defaults();
        assert_eq!((opts.low, opts.critical), (20, 5));
        assert_eq!(opts.with_low(5).critical, 3);
        assert_eq!(opts.with_low(10).with_critical(10).low, 15);
        assert_eq!(opts.with_low(0).with_critical(10).low, 0);
        assert_eq!(opts.with_critical(0).with_low(15).critical, 0);
        assert_eq!(
            Options::decode(&json!({"low":10,"critical":15}), IconMetric::Auto).critical,
            5
        );
    }

    #[test]
    fn liquid_glass_round_trips_independently_of_tile_background() {
        for background in [
            Background::Clear,
            Background::Tint,
            Background::Solid,
            Background::Black,
        ] {
            let options = Options {
                theme: Theme::LiquidGlass,
                background,
                ..Options::defaults()
            };
            let saved = options.encode();
            assert_eq!(saved["theme"], "LiquidGlass");
            assert_eq!(Options::decode(&saved, IconMetric::Auto), options);
        }
        assert_eq!(Options::defaults().theme, Theme::Dark);
    }

    #[test]
    fn taskbar_settings_round_trip_with_safe_defaults() {
        assert_eq!(
            Options::decode(&json!({"refresh":0}), IconMetric::Weekly).refresh,
            60
        );
        let defaults = Options::decode(
            &json!({"scale":0,"monitor":77,"accent":300,"style":"unknown","refresh":1,"floating":[0,"x"]}),
            IconMetric::Auto,
        );
        assert_eq!(defaults, Options::decode(&Value::Null, IconMetric::Auto));
        assert!(defaults.floating.is_none() && defaults.always_on_top);
        assert!(
            !defaults.hotkey
                && defaults.low == 20
                && defaults.critical == 5
                && !defaults.sound
                && defaults.reset_alert
                && defaults.banked_alert
                && defaults.credit_alert
                && !defaults.exhausted
        );
        let edited = Options {
            providers: Providers::Active,
            last_active: Some(Provider::Claude),
            claude_first: true,
            codex: IconMetric::FiveHour,
            claude: IconMetric::Weekly,
            credits: false,
            theme: Theme::Light,
            background: Background::Clear,
            accent: 4,
            brand: false,
            style: Style::Ring,
            scale: 85,
            left: true,
            monitor: 0,
            inset: 15,
            floating: Some((-1350, 920)),
            always_on_top: false,
            tips: false,
            resets: false,
            updated: false,
            refresh: 180,
            animations: Animations::System,
            hotkey: true,
            low: 15,
            critical: 10,
            exhausted: true,
            reset_alert: false,
            banked_alert: false,
            credit_alert: false,
            auto_use: true,
            lead_minutes: 7,
            expiry_hours: 12,
            claude_reminder: Some(ClaudeReminder {
                expiry: 1_840_000_000,
                minutes: 15,
            }),
            quiet: false,
            sound: true,
            chime: Chime::Message,
            emails: false,
            history: false,
            estimates: false,
            method: ForecastMethod::RecentPace,
            quiet_hours: QuietHoursMode::Off,
            auto_check: false,
            auto_install: false,
        };
        assert_eq!(Options::decode(&edited.encode(), IconMetric::Auto), edited);
    }
}
