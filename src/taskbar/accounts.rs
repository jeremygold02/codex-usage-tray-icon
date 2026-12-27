//! Optional account labels live only in the widget's memory. Only the
//! providers currently visible in the widget need an identity lookup.
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::data::Provider;
use crate::codex;

const INTERVAL: Duration = Duration::from_secs(120);
const CLAUDE_TIMEOUT: Duration = Duration::from_secs(12);
const MAX_STATUS_BYTES: u64 = 64 * 1024;

#[derive(Default)]
pub struct Accounts {
    codex: Account,
    claude: Account,
}

impl Accounts {
    pub fn sync(&mut self, enabled: bool, visible: &[Provider], force: bool) -> bool {
        let mut changed = false;
        for (provider, account) in [
            (Provider::Codex, &mut self.codex),
            (Provider::Claude, &mut self.claude),
        ] {
            changed |= account.sync(provider, enabled && visible.contains(&provider), force);
        }
        changed
    }

    pub fn email(&self, provider: Provider) -> Option<&str> {
        match provider {
            Provider::Codex => self.codex.email.as_deref(),
            Provider::Claude => self.claude.email.as_deref(),
        }
    }
}

#[derive(Default)]
struct Account {
    email: Option<String>,
    pending: Option<Receiver<Option<String>>>,
    last_attempt: Option<Instant>,
}

impl Account {
    fn sync(&mut self, provider: Provider, visible: bool, force: bool) -> bool {
        if !visible {
            // Dropping this receiver also discards any late result from a
            // lookup started before the provider or the option was hidden.
            self.pending = None;
            self.last_attempt = None;
            return self.email.take().is_some();
        }
        let mut changed = false;
        if let Some(rx) = &self.pending {
            let email = match rx.try_recv() {
                Ok(email) => email,
                Err(TryRecvError::Disconnected) => None,
                Err(TryRecvError::Empty) => return false,
            };
            self.pending = None;
            changed = self.email != email;
            self.email = email;
        }
        if force
            || self
                .last_attempt
                .is_none_or(|last| last.elapsed() >= INTERVAL)
        {
            let (tx, rx) = mpsc::channel();
            self.pending = Some(rx);
            self.last_attempt = Some(Instant::now());
            thread::spawn(move || {
                let email = match provider {
                    Provider::Codex => codex::account_email(),
                    Provider::Claude => claude_email(),
                };
                let _ = tx.send(email.as_deref().and_then(display_email));
            });
        }
        changed
    }
}

fn display_email(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let (user, domain) = trimmed.split_once('@')?;
    if user.is_empty()
        || domain.is_empty()
        || domain.contains('@')
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return None;
    }
    Some(trimmed.to_owned())
}

fn claude_status(mut output: impl Read) -> Option<String> {
    let mut bytes = Vec::new();
    let size = output
        .by_ref()
        .take(MAX_STATUS_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if size > MAX_STATUS_BYTES as usize {
        return None;
    }
    let status: Value = serde_json::from_slice(&bytes).ok()?;
    if status["loggedIn"] != true {
        return None;
    }
    status["email"].as_str().map(str::to_owned)
}

fn claude_email() -> Option<String> {
    // Require a native executable on an absolute PATH entry. Do not let
    // Windows fall back to a command in the widget's working directory.
    let path = std::env::var_os("PATH")?;
    let command = std::env::split_paths(&path)
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join("claude.exe"))
        .find(|candidate| candidate.is_file())?;
    let mut child = Command::new(command)
        .args(["auth", "status", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;

    // Drain the pipe while waiting for the process. A full pipe or an
    // inherited handle that stays open must not stall subsequent checks.
    let output = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(claude_status(output));
    });
    let deadline = Instant::now() + CLAUDE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                return rx
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .ok()?;
            }
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_signed_in_claude_status_can_supply_an_address() {
        let status = |json: &str| claude_status(json.as_bytes());
        assert_eq!(
            status(r#"{"loggedIn":true,"email":"user@example.test"}"#).as_deref(),
            Some("user@example.test")
        );
        assert_eq!(
            status(r#"{"loggedIn":false,"email":"user@example.test"}"#),
            None
        );
        assert_eq!(status(r#"{"loggedIn":true,"email":null}"#), None);
        assert_eq!(status("invalid"), None);
        assert_eq!(claude_status(std::io::repeat(b' ')), None);
        assert_eq!(display_email("label\nuser@example.test"), None);
        assert_eq!(display_email("not-an-address"), None);
    }

    #[test]
    fn hidden_disabled_and_failed_lookups_clear_their_labels() {
        let mut accounts = Accounts::default();
        let (tx, rx) = mpsc::channel();
        accounts.codex.pending = Some(rx);
        accounts.codex.last_attempt = Some(Instant::now());
        accounts.claude.email = Some("old@example.test".to_owned());
        tx.send(Some("user@example.test".to_owned())).unwrap();
        assert!(accounts.sync(true, &[Provider::Codex], false));
        assert_eq!(accounts.email(Provider::Claude), None);
        assert_eq!(accounts.email(Provider::Codex), Some("user@example.test"));
        assert!(!accounts.sync(true, &[Provider::Codex], false));
        assert!(accounts.codex.pending.is_none());
        let (tx, rx) = mpsc::channel();
        accounts.codex.pending = Some(rx);
        tx.send(None).unwrap();
        assert!(accounts.sync(true, &[Provider::Codex], false));
        assert_eq!(accounts.email(Provider::Codex), None);

        let (tx, rx) = mpsc::channel();
        accounts.codex.pending = Some(rx);
        accounts.codex.email = Some("old@example.test".to_owned());
        assert!(accounts.sync(false, &[Provider::Codex], false));
        assert!(tx.send(Some("late@example.test".to_owned())).is_err());
        assert_eq!(accounts.email(Provider::Codex), None);
    }
}
