//! Looks for a newer release and installs it when the app isn't in use.

use std::time::{Duration, Instant};

use super::{Command, Handled, Update, Worker, text};
use crate::{
    config::Config,
    update::{self, Ready, Version},
};

/// How long the app must be unused before it updates by itself.
const IDLE: Duration = Duration::from_secs(60);

impl Worker {
    pub(super) fn watch_update(&mut self) {
        if !self.config.auto_update || !update::supported() {
            return;
        }
        if Instant::now() >= self.next_update_check {
            self.check_for_update();
        }
        let unused = self.live.is_none()
            && self.login.is_none()
            && !self.popup_open
            && self.last_used.elapsed() > IDLE;
        let version = self.update.as_ref().map(|u| u.version.to_string());
        if unused
            && matches!(self.state.update, Update::Ready(_))
            && self.config.update_tried != version
        {
            self.config.update_tried = version.clone();
            Config::update(|c| c.update_tried = version);
            let _ = self.install_update(false);
        }
    }

    /// Newer than both this app and an update that is already waiting.
    pub(super) fn check_for_update(&mut self) {
        self.next_update_check = Instant::now() + Duration::from_secs(24 * 3600);
        if self.checking_update || self.state.update == Update::Installing {
            return;
        }
        self.checking_update = true;
        let known = self.update.as_ref().map(|u| u.version);
        let than = known.unwrap_or_else(Version::current);
        let commands = self.commands.clone();
        std::thread::spawn(move || {
            let _ = commands.send(Command::UpdateChecked(update::fetch(than).map_err(text)));
        });
    }

    pub(super) fn update_checked(
        &mut self,
        result: Result<Option<Ready>, String>,
    ) -> Result<(), String> {
        self.checking_update = false;
        if self.state.update == Update::Installing {
            return Ok(());
        }
        // Only a check the user asked for reports that there is nothing new, or why it failed.
        let asked = self.state.update == Update::Checking;
        let failed = match result {
            Ok(Some(ready)) => {
                self.update = Some(ready);
                None
            }
            Ok(None) => None,
            Err(e) => {
                self.next_update_check = Instant::now() + Duration::from_secs(3600);
                log::warn!("update check: {e}");
                Some(format!("Could not check for updates: {e}"))
            }
        };
        self.show_ready_update();
        match failed {
            Some(e) if asked => return Err(e),
            None if asked && self.update.is_none() => self.state.update = Update::UpToDate,
            _ => {}
        }
        Ok(())
    }

    pub(super) fn show_ready_update(&mut self) {
        self.state.update = match &self.update {
            Some(ready) => Update::Ready(ready.version.to_string()),
            None => Update::None,
        };
    }

    pub(super) fn install_update(&mut self, show: bool) -> Handled {
        let Some(ready) = self.update.clone() else {
            return Ok(());
        };
        self.state.update = Update::Installing;
        // The installer asks this app to quit, so this thread has to stay responsive.
        let commands = self.commands.clone();
        std::thread::spawn(move || {
            if let Err(e) = ready.install(show) {
                let _ = commands.send(Command::UpdateFailed(text(e)));
            }
        });
        Ok(())
    }

    pub(super) fn toggle_auto_update(&mut self) -> Handled {
        let on = !self.config.auto_update;
        self.config.auto_update = on;
        self.state.auto_update = on;
        Config::update(|c| c.auto_update = on);
        Ok(())
    }

    /// A check the user asked for, so the pop-up says what came of it.
    pub(super) fn ask_for_update(&mut self) -> Handled {
        if self.state.update != Update::Installing {
            self.state.update = Update::Checking;
        }
        self.check_for_update();
        Ok(())
    }

    pub(super) fn update_failed(&mut self, error: &str) -> Handled {
        self.show_ready_update();
        Err(format!("Update not installed: {error}"))
    }
}
