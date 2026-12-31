//! Sonos control. [`LocalBackend`] speaks UPnP to players on the LAN and needs no
//! account. [`CloudBackend`] uses the official Control API and needs a login.

mod cloud;
mod discovery;
mod local;
#[cfg(any(test, feature = "mock"))]
pub mod mock;
mod model;
mod soap;

pub use cloud::{ClientConfig, CloudBackend, PendingLogin, Tokens};
pub use discovery::{Found, discover};
pub use local::LocalBackend;
pub use model::{Backend, Group, PlayState, Player};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no Sonos players found on this network")]
    NoPlayers,
    /// Players are present but refuse unauthenticated local control.
    #[error("this Sonos system does not allow local control; sign in to continue")]
    LoginRequired,
    #[error("Sonos refused {action} (error {code})")]
    Upnp { action: String, code: u32 },
    #[error("could not reach Sonos: {0}")]
    Network(String),
    #[error("unexpected response from Sonos: {0}")]
    Protocol(String),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<ureq::Error> for Error {
    fn from(e: ureq::Error) -> Self {
        Error::Network(e.to_string())
    }
}

pub(crate) fn agent(timeout_ms: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_millis(timeout_ms)))
        .http_status_as_error(false)
        .build()
        .into()
}
