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
pub struct Banked {
    engine: ResetEngine,
    settings: ResetSettings,
    enabled: bool,
    due: Option<i64>,
    last: Option<Usage>,
    pending: Option<Receiver<(RedemptionOutcome, Option<u64>)>>,
    notices: Vec<String>,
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

    pub fn take_notice(&mut self) -> Option<String> {
        (!self.notices.is_empty()).then(|| std::mem::take(&mut self.notices).join("\n"))
    }

    pub fn latest(&self) -> Option<&Usage> {
        self.last.as_ref()
    }

    pub fn configure(&mut self, opts: Options, now: i64) {
        let visible = opts.providers != Providers::Claude;
        let auto = visible && opts.auto_use;
        let remind = visible && opts.expiry_hours > 0;
        let cfg = &mut self.settings;
        if !visible {
            self.last = None;
        }
        if self.enabled != (auto || remind)
            || cfg.auto_redeem_reset_credits != auto
            || cfg.auto_redeem_lead_minutes != opts.lead_minutes
            || cfg.reset_expiry_reminders != remind
            || cfg.reset_expiry_lead_hours != opts.expiry_hours
        {
            self.enabled = auto || remind;
            cfg.auto_redeem_reset_credits = auto;
            cfg.auto_redeem_lead_minutes = opts.lead_minutes;
            cfg.reset_expiry_reminders = remind;
            cfg.reset_expiry_lead_hours = opts.expiry_hours;
            // Changing the lead time always revalidates the current account.
            self.due = self.enabled.then_some(now);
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
        self.last = Some(usage.clone());
        if !self.enabled {
            return;
        }
        // Session logs have no inventory of newly granted resets. Check for
        // changes every five minutes, or sooner at an exact expiry deadline.
        self.due = Some(now.saturating_add(300));
        let (step, _) =
            self.engine
                .refresh_banked(usage, &self.settings, now, &mut new_idempotency_key);
        self.apply(step, now);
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
            self.notices.push(format!("Codex · {}", note.text));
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
        self.pending = None;
        let error = self
            .engine
            .redemption_record(&outcome, now)
            .and_then(|record| self.store_attempt(record).err());
        // Even a retry must be backed by a new account response. Do not
        // select a second reset against the previous inventory.
        let step = self.engine.redemption_finished(
            &outcome,
            error.as_deref(),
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
        delay
    }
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
    use crate::model::{LimitWindow, ResetCredit, WEEKLY_MINUTES};

    #[test]
    fn one_minute_lead_revalidates_then_selects_only_an_eligible_reset() {
        let mut bank = Banked::default();
        let opts = Options {
            auto_use: true,
            lead_minutes: 1,
            ..Options::defaults()
        };
        bank.configure(opts, 100);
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
