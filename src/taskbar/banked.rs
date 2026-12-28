//! Banked resets only come from Codex's account endpoint. A local quota
//! change can update the tiles, but it can never authorize a redemption.
use super::data::Providers;
use super::options::Options;
use crate::codex;
use crate::model::{RedemptionOutcome, Usage};
use crate::paths;
use crate::resets::redemption::{new_idempotency_key, AutoRedeemAttempt};
use crate::resets::{ResetEngine, ResetSettings, Step, TimerChange};
use crate::settings::Settings;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

#[derive(Default)]
pub struct BankedNotices {
    pub lines: Vec<String>,
    pub redeemed: bool,
    pub removed_unexpired: bool,
}

#[derive(Default)]
pub struct Banked {
    engine: ResetEngine,
    settings: ResetSettings,
    enabled: bool,
    notify_grants: bool,
    due: Option<i64>,
    last: Option<Usage>,
    pending: Option<Receiver<(RedemptionOutcome, Option<u64>)>>,
    notices: BankedNotices,
}

impl Banked {
    pub fn load() -> Self {
        Self {
            engine: ResetEngine::load(
                &paths::data_file(paths::BANKED_RESETS_FILE),
                &paths::data_file(paths::RESET_REMINDERS_FILE),
            ),
            settings: Settings::load().reset_settings(),
            ..Self::default()
        }
    }

    pub fn running(&self) -> bool {
        self.pending.is_some()
    }

    pub fn due(&self, now: i64) -> bool {
        self.enabled && !self.running() && self.due.is_some_and(|at| at <= now)
    }

    pub fn take_notices(&mut self) -> BankedNotices {
        std::mem::take(&mut self.notices)
    }

    pub fn latest(&self) -> Option<&Usage> {
        self.last.as_ref()
    }

    pub fn configure(&mut self, opts: Options, now: i64) {
        let visible = opts.providers != Providers::Claude;
        let auto = visible && opts.auto_use;
        let remind = visible && opts.expiry_hours > 0;
        self.notify_grants = visible && opts.banked_alert;
        let enabled = auto || remind || self.notify_grants;
        let cfg = &mut self.settings;
        if !visible {
            self.last = None;
        }
        if self.enabled != enabled
            || cfg.auto_redeem_reset_credits != auto
            || cfg.auto_redeem_lead_minutes != opts.lead_minutes
            || cfg.reset_expiry_reminders != remind
            || cfg.reset_expiry_lead_hours != opts.expiry_hours
        {
            self.enabled = enabled;
            cfg.auto_redeem_reset_credits = auto;
            cfg.auto_redeem_lead_minutes = opts.lead_minutes;
            cfg.reset_expiry_reminders = remind;
            cfg.reset_expiry_lead_hours = opts.expiry_hours;
            // Only expiry-sensitive actions need an immediate account check.
            // A normal fallback response can establish the grant baseline first.
            self.due = if auto || remind {
                Some(now)
            } else {
                self.notify_grants.then_some(now.saturating_add(300))
            };
        }
    }

    pub fn failed(&mut self, now: i64) {
        if self.due(now) {
            self.due = Some(now.saturating_add(15));
        }
    }

    pub fn account(&mut self, usage: &Usage, now: i64) {
        if self.running() || !(0..=30).contains(&now.saturating_sub(usage.updated_at)) {
            self.failed(now);
            return;
        }
        if let Some(previous) = self.last.replace(usage.clone()) {
            self.notices.removed_unexpired |= removed_unexpired(&previous, usage);
        }
        if !self.enabled {
            return;
        }
        // Session logs have no inventory of newly granted resets. Check for
        // changes every five minutes, or sooner at an exact expiry deadline.
        self.due = Some(now.saturating_add(300));
        let step = self.observe_inventory(usage, now);
        self.apply(step, now);
    }

    fn observe_inventory(&mut self, usage: &Usage, now: i64) -> Step {
        let (step, grant) =
            self.engine
                .refresh_banked(usage, &self.settings, now, &mut new_idempotency_key);
        if let Some(grant) = grant.filter(|_| self.notify_grants) {
            self.notices.lines.push(format!("Codex · {}", grant.text));
        }
        step
    }

    fn store_attempt(&mut self, attempt: AutoRedeemAttempt) -> Result<(), String> {
        // The two interfaces share the attempt record. Each keeps its own
        // notification and auto-use preferences.
        self.settings.auto_redeem_attempt = attempt;
        Settings::load().store_redemption_attempt(&self.settings.auto_redeem_attempt)
    }

    fn apply(&mut self, step: Step, now: i64) {
        self.engine.save(
            &step,
            &paths::data_file(paths::BANKED_RESETS_FILE),
            &paths::data_file(paths::RESET_REMINDERS_FILE),
        );
        for note in &step.notifications {
            self.notices.lines.push(format!("Codex · {}", note.text));
        }
        if !self.enabled {
            return;
        }
        self.due = next_check(self.due, &step, now);
        if let Some(plan) = step.redemption {
            // Persist the request key before calling the CLI, even on retry.
            if let Err(error) = self.store_attempt(plan.attempt) {
                let failed = self.engine.redemption_not_saved(&error, now);
                self.apply(failed, now);
                return;
            }
            let (tx, rx) = mpsc::channel();
            self.pending = Some(rx);
            thread::spawn(move || {
                let outcome = codex::redeem_with_cooldown(&plan.credit_id, &plan.idempotency_key);
                let _ = tx.send(outcome);
            });
        }
    }

    /// Return the server's cooldown to the same gate used for manual checks.
    pub fn poll(&mut self, now: i64) -> Option<u64> {
        let (outcome, delay) = match self.pending.as_ref()?.try_recv() {
            Ok(value) => value,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => (
                RedemptionOutcome::Failed("The reset request was interrupted.".into()),
                None,
            ),
        };
        let error = self
            .engine
            .redemption_record(&outcome, now)
            .and_then(|record| self.store_attempt(record).err());
        self.finish(&outcome, error.as_deref(), now);
        delay
    }

    fn finish(&mut self, outcome: &RedemptionOutcome, error: Option<&str>, now: i64) {
        self.pending = None;
        self.notices.redeemed = matches!(
            outcome,
            RedemptionOutcome::Reset | RedemptionOutcome::AlreadyRedeemed
        );
        // Even a retry must be backed by a new account response. Do not
        // select a second reset against the previous inventory.
        let step = self.engine.redemption_finished(
            outcome,
            error,
            None,
            &self.settings,
            now,
            &mut new_idempotency_key,
        );
        if step.refresh {
            self.last = None;
        } else {
            self.due = Some(now.saturating_add(60));
        }
        self.apply(step, now);
    }
}

// A count drop alone could be expiry. Only associate an external redemption
// with a quota increase when a complete inventory lost a still-valid ID.
fn removed_unexpired(before: &Usage, after: &Usage) -> bool {
    if (after.reset_count.is_none() && after.resets.is_empty())
        || after.reset_count.is_some_and(|n| n > after.resets.len())
        || after
            .resets
            .iter()
            .any(|r| r.id.as_deref().is_none_or(str::is_empty))
    {
        return false;
    }
    before.resets.iter().any(|r| {
        r.expires_at.is_some_and(|t| t > after.updated_at)
            && r.id.as_deref().is_some_and(|id| !id.is_empty())
            && !after.resets.iter().any(|next| next.id == r.id)
    })
}

fn next_check(mut due: Option<i64>, step: &Step, now: i64) -> Option<i64> {
    if step.refresh {
        return Some(now);
    }
    for timer in [step.redemption_timer, step.reminder_timer] {
        if let TimerChange::FireAt(at) = timer {
            due = Some(due.map_or(at, |previous| previous.min(at)));
        }
    }
    due
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Credits, LimitWindow, ResetCredit, WEEKLY_MINUTES};
    use crate::taskbar::{alerts::Alerts, data::Feed};

    fn banked_usage() -> Usage {
        let mut usage = Usage::from_windows(
            100,
            None,
            Some(LimitWindow {
                used_percent: 33.,
                window_minutes: WEEKLY_MINUTES,
                resets_at: Some(4000),
            }),
        );
        usage.resets.push(ResetCredit {
            id: Some("one".into()),
            reset_type: Some("codexRateLimits".into()),
            title: None,
            expires_at: Some(210),
        });
        usage
    }

    #[test]
    fn grants_work_without_auto_use_or_expiry_reminders() {
        let mut bank = Banked::default();
        let opts = Options::defaults();
        bank.configure(opts, 100);
        assert!(!bank.settings.auto_redeem_reset_credits && !bank.settings.reset_expiry_reminders);
        assert!(!bank.due(399) && bank.due(400));
        let mut empty = banked_usage();
        empty.resets.clear();
        empty.reset_count = Some(0);
        bank.observe_inventory(&empty, 100);
        assert!(bank.take_notices().lines.is_empty());
        assert!(bank
            .observe_inventory(&banked_usage(), 150)
            .redemption
            .is_none());
        let lines = bank.take_notices().lines;
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("1 banked reset is now available"));
        bank.observe_inventory(&banked_usage(), 151);
        assert!(bank.take_notices().lines.is_empty());
        bank.configure(
            Options {
                banked_alert: false,
                expiry_hours: 1,
                ..opts
            },
            152,
        );
        let mut next = banked_usage();
        next.resets[0].id = Some("two".into());
        next.resets[0].expires_at = Some(5000);
        bank.observe_inventory(&next, 153);
        assert!(bank.take_notices().lines.is_empty());
    }

    #[test]
    fn an_expired_or_unreported_reset_is_not_a_redemption() {
        let before = banked_usage();
        let mut after = Usage::from_windows(150, None, None);
        assert!(!removed_unexpired(&before, &after));
        after.reset_count = Some(1);
        assert!(!removed_unexpired(&before, &after));
        after.reset_count = Some(0);
        assert!(removed_unexpired(&before, &after));
        after.updated_at = 210;
        assert!(!removed_unexpired(&before, &after));
    }

    #[test]
    fn redemption_and_quota_arriving_in_either_order_produce_one_reset_notice() {
        for quota_first in [false, true] {
            let opts = Options {
                auto_use: true,
                lead_minutes: 1,
                ..Options::defaults()
            };
            let mut feed = Feed::new();
            feed.banked = Banked::default();
            feed.banked.configure(opts, 150);
            let mut alerts = Alerts::default();
            let mut usage = banked_usage();
            usage.updated_at = 150;
            usage.credits = Some(Credits::Balance(5.));
            feed.codex.usage = Some(usage.clone());
            assert!(alerts.observe(&mut feed, opts, 150).is_none());
            // Exercise the engine in memory. Never submit or persist the plan.
            let (step, _) =
                feed.banked
                    .engine
                    .refresh_banked(&usage, &feed.banked.settings, 150, &mut || {
                        Some("test-key".into())
                    });
            assert!(step.redemption.is_some());
            let (_tx, rx) = mpsc::channel();
            feed.banked.pending = Some(rx);
            usage.weekly.as_mut().unwrap().used_percent = 0.;
            if quota_first {
                feed.codex.usage = Some(usage.clone());
                assert!(alerts.observe(&mut feed, opts, 151).is_none());
            }
            feed.banked.finish(&RedemptionOutcome::Reset, None, 152);
            let notice = alerts.observe(&mut feed, opts, 152).unwrap();
            assert_eq!(
                notice,
                "Codex · An expiring limit reset was used automatically."
            );
            usage.credits = Some(Credits::Balance(8.));
            feed.codex.usage = Some(usage);
            assert_eq!(
                alerts.observe(&mut feed, opts, 153).as_deref(),
                Some("Codex · Credits added · +3 · 8 available")
            );
            assert!(alerts.observe(&mut feed, opts, 154).is_none());
        }
    }

    #[test]
    fn one_minute_lead_revalidates_then_selects_only_an_eligible_reset() {
        let mut bank = Banked::default();
        let opts = Options {
            auto_use: true,
            lead_minutes: 1,
            ..Options::defaults()
        };
        bank.configure(opts, 100);
        let mut usage = banked_usage();
        // Exercise only the decision engine. No CLI, disk or notifications.
        let mut key = || Some("test-key".to_string());
        let (step, _) = bank
            .engine
            .refresh_banked(&usage, &bank.settings, 100, &mut key);
        assert!(step.redemption.is_none());
        assert_eq!(next_check(Some(400), &step, 100), Some(150));
        usage.updated_at = 150;
        usage.weekly.as_mut().unwrap().used_percent = 0.;
        let (step, _) = bank
            .engine
            .refresh_banked(&usage, &bank.settings, 150, &mut key);
        assert!(step.redemption.is_none());
        usage.weekly.as_mut().unwrap().used_percent = 20.;
        let (step, _) = bank
            .engine
            .refresh_banked(&usage, &bank.settings, 150, &mut key);
        assert_eq!(step.redemption.unwrap().credit_id, "one");
        let (step, _) = bank
            .engine
            .refresh_banked(&usage, &bank.settings, 151, &mut key);
        assert!(step.redemption.is_none());
    }

    #[test]
    fn a_disabled_provider_or_expired_response_cannot_trigger_a_redemption() {
        let mut bank = Banked::default();
        let opts = Options {
            auto_use: true,
            ..Options::defaults()
        };
        bank.configure(opts, 100);
        bank.account(&Usage::from_windows(45, None, None), 100);
        assert!(bank.latest().is_none() && !bank.running());
        assert!(bank.due(115));
        bank.configure(
            Options {
                providers: Providers::Claude,
                ..opts
            },
            115,
        );
        assert!(!bank.due(120));
        bank.configure(opts, 121);
        assert!(bank.due(121));
    }
}
