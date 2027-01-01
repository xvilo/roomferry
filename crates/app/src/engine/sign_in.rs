//! Signing in to a Sonos account, for systems that refuse local control.

use roomferry_sonos::{CloudBackend, Error, PendingLogin, Tokens};

use super::{Command, Handled, Login, Via, Worker, text};
use crate::{
    config::{Config, secrets},
    login::CallbackListener,
};

impl Worker {
    pub(super) fn update_login_state(&mut self) {
        self.state.login = if self.cloud.is_some() {
            Login::SignedIn
        } else if self.login.is_some() {
            Login::WaitingForBrowser
        } else {
            Login::SignedOut
        };
    }

    pub(super) fn use_cloud(&mut self, tokens: Tokens) {
        self.cloud = Some(CloudBackend::new(
            self.config.sonos.clone(),
            tokens,
            secrets::store,
        ));
    }

    pub(super) fn sign_in(&mut self) -> Result<(), String> {
        // Pick up credentials that were just added to the file.
        self.config.sonos = Config::load(&self.settings).map_err(text)?.sonos;
        let pending = PendingLogin::new(self.config.sonos.clone()).map_err(text)?;
        self.login = None;
        let commands = self.commands.clone();
        let listener = CallbackListener::start(move |address| {
            let _ = commands.send(Command::FinishSignIn(address));
        })
        .map_err(|e| format!("Could not wait for the browser: {e}"))?;
        self.state.open_url = Some(pending.authorize_url());
        self.login = Some((pending, listener));
        self.update_login_state();
        Ok(())
    }

    pub(super) fn finish_sign_in(&mut self, address: &str) -> Result<(), String> {
        let Some((pending, _)) = &self.login else {
            return Ok(());
        };
        let tokens = match pending.finish(address) {
            Ok(tokens) => tokens,
            Err(Error::LoginRequired) if self.config.sonos.has_own_credentials() => {
                return Err("Sonos rejected the sign-in. Check the developer credentials.".into());
            }
            Err(Error::LoginRequired) => {
                return Err("The sign-in was refused. Choose Sign in to try again.".into());
            }
            Err(e) => return Err(text(e)),
        };
        secrets::store(&tokens);
        self.login = None;
        self.use_cloud(tokens);
        self.update_login_state();
        self.poll();
        Ok(())
    }

    pub(super) fn cancel_sign_in(&mut self) -> Handled {
        self.login = None;
        self.update_login_state();
        Ok(())
    }

    pub(super) fn sign_out(&mut self) -> Handled {
        if self.via == Via::Cloud {
            self.stop();
        }
        secrets::clear();
        self.cloud = None;
        self.via = Via::Local;
        self.update_login_state();
        self.poll();
        Ok(())
    }
}
