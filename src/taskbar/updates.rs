//! Drive update checks and verified downloads from the taskbar timer.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use crate::timefmt::now_unix;
use crate::update::{
    self, CheckOutcome, CheckRequest, Installation, Session, SettingsWindow, StageOutcome,
    StagedUpdate, Startup, SystemHost, Trigger, UpdateError, UpdateInfo,
};

type Pending<T> = Receiver<Result<T, UpdateError>>;

pub struct Updates {
    installation: Option<Installation>,
    session: Session,
    checking: Option<Pending<UpdateInfo>>,
    staging: Option<Pending<StagedUpdate>>,
    ready: Option<StagedUpdate>,
    status: String,
}

impl Updates {
    pub fn new(startup: &Startup) -> Self {
        Self::for_installation(startup, Installation::current())
    }

    fn for_installation(startup: &Startup, installation: Option<Installation>) -> Self {
        let status = match &installation {
            None => "Cannot locate the installed executable.".to_string(),
            Some(_) if matches!(startup, Startup::UpdateFailed(_)) => {
                "Update rolled back. Check manually to retry.".to_string()
            }
            Some(app) => format!("Version {}", app.version),
        };
        Self {
            installation,
            session: Session::new(startup),
            checking: None,
            staging: None,
            ready: None,
            status,
        }
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn take_ready(&mut self) -> Option<StagedUpdate> {
        self.ready.take()
    }

    pub fn tick(
        &mut self,
        automatic_checks: bool,
        auto_install: bool,
        manual: bool,
        panel_open: bool,
    ) -> bool {
        let Some(app) = &self.installation else {
            return false;
        };
        if manual || automatic_checks {
            let trigger = if manual {
                Trigger::Manual
            } else {
                Trigger::Automatic
            };
            if self.session.request_check(trigger, now_unix()) == CheckRequest::Start {
                let app = app.clone();
                self.checking = Some(worker(move || update::check(&app, &SystemHost)));
                return self.show("Checking for updates...");
            }
        }

        let automatic_install = automatic_checks && auto_install;
        if let Some(result) = poll(&mut self.checking) {
            let missing_asset = matches!(&result, Ok(info) if info.asset_name.is_empty());
            return match self.session.check_finished(result).1 {
                CheckOutcome::Install(info) => {
                    if !automatic_install && self.session.defer_automatic_install() {
                        return self.show(&format!("Update available: {}", info.latest_version));
                    }
                    let app = app.clone();
                    self.staging = Some(worker(move || update::stage(&info, &app, &SystemHost)));
                    self.show("Downloading and verifying update...")
                }
                CheckOutcome::UpToDate { .. } => self.show(&format!("Up to date: {}", app.version)),
                CheckOutcome::NotInstallable { .. } if missing_asset => {
                    self.show("No taskbar update available yet.")
                }
                CheckOutcome::NotInstallable { .. } => {
                    self.show("Cannot install this release safely.")
                }
                CheckOutcome::Failed { .. } => self.show("Update check failed. Try again later."),
            };
        }

        let just_staged = match poll(&mut self.staging) {
            Some(result) => match self.session.stage_finished(result).1 {
                StageOutcome::Ready => true,
                StageOutcome::Failed { .. } => {
                    return self.show("Could not prepare the update. Try again later.");
                }
            },
            None => false,
        };
        // A setting may have changed while downloading or waiting for the panel.
        // Let the worker finish before discarding its file or starting a new one.
        if self.staging.is_none() && !automatic_install && self.session.defer_automatic_install() {
            return self.show("Update available. Check manually to install.");
        }
        let settings = if panel_open {
            SettingsWindow::Open {
                unsaved_changes: false,
            }
        } else {
            SettingsWindow::Closed
        };
        if let Some(staged) = self.session.take_ready(settings) {
            self.ready = Some(staged);
            return self.show("Restarting to install update...");
        }
        just_staged && self.show("Update ready. Close the panel to restart.")
    }

    fn show(&mut self, text: &str) -> bool {
        if self.status == text {
            return false;
        }
        self.status.clear();
        self.status.extend(text.chars().take(55));
        true
    }
}

fn worker<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T, UpdateError> + Send + 'static,
) -> Pending<T> {
    let (tx, rx) = mpsc::channel();
    // If starting the worker fails, poll sees a disconnected channel.
    let _ = thread::Builder::new().spawn(move || {
        let _ = tx.send(operation());
    });
    rx
}

fn poll<T>(pending: &mut Option<Pending<T>>) -> Option<Result<T, UpdateError>> {
    let result = match pending.as_ref()?.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err(UpdateError::PreparationFailed),
    };
    *pending = None;
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::InstallFailure;
    use crate::version::{RELEASE_ASSET_NAME, TASKBAR_ASSET_NAME};

    fn app(name: &str) -> Installation {
        Installation {
            executable: name.into(),
            version: "1.0.0".to_string(),
        }
    }

    #[test]
    fn a_rollback_pauses_automatic_checks_for_this_run() {
        let startup = Startup::UpdateFailed(InstallFailure::TimedOut);
        let mut updates = Updates::for_installation(&startup, Some(app(TASKBAR_ASSET_NAME)));
        assert!(!updates.tick(true, true, false, false));
        assert!(updates.status().contains("rolled back"));
        assert!(updates.checking.is_none());
    }

    #[test]
    fn checking_without_auto_install_reports_the_version_and_stays_idle() {
        for (name, asset) in [
            (RELEASE_ASSET_NAME, RELEASE_ASSET_NAME),
            (TASKBAR_ASSET_NAME, TASKBAR_ASSET_NAME),
            ("renamed.exe", RELEASE_ASSET_NAME),
        ] {
            let mut updates = Updates::for_installation(&Startup::Normal, Some(app(name)));
            assert!(!updates.tick(false, true, false, false));
            updates
                .session
                .request_check(Trigger::Automatic, now_unix());
            let (tx, rx) = mpsc::channel();
            updates.checking = Some(rx);
            assert!(!updates.tick(true, false, false, true));
            tx.send(Ok(UpdateInfo {
                current_version: "1.0.0".into(),
                latest_version: "2.0.0".into(),
                update_available: true,
                can_install: true,
                release_url: String::new(),
                repository_url: String::new(),
                asset_name: asset.into(),
                asset_url: String::new(),
                asset_size: 0,
                asset_sha256: String::new(),
                message: String::new(),
            }))
            .unwrap();

            assert!(updates.tick(true, false, false, true));
            assert_eq!(updates.status(), "Update available: 2.0.0");
            assert!(updates.staging.is_none() && updates.take_ready().is_none());
            assert!(!updates.tick(true, false, false, false));
            assert_eq!(updates.session.busy_label(), None);
        }
    }
}
