//! What the UI sends to the engine and what it gets back to draw.

use crossbeam_channel::Sender;
use roomferry_audio::{DriverInstall, Kind, Source};
use roomferry_sonos::Group;

use crate::update::Ready;

#[derive(Debug)]
pub enum Command {
    Refresh,
    /// Use the group containing this player as the output.
    Select(String),
    SetSource(String),
    Start,
    Stop,
    Join {
        player: String,
        group: String,
    },
    Leave {
        player: String,
    },
    Volume {
        group: String,
        volume: u8,
    },
    /// One room of a group.
    PlayerVolume {
        player: String,
        volume: u8,
    },
    Mute {
        group: String,
        muted: bool,
    },
    RouteSystemAudio,
    /// Install the bundled audio driver, or open the page of one.
    InstallDriver,
    DriverInstalled(Result<DriverInstall, String>),
    /// Silence this computer while streaming.
    SetMuteHere(bool),
    SignIn,
    FinishSignIn(String),
    CancelSignIn,
    SignOut,
    DismissNotice,
    PopupOpen(bool),
    ToggleAutoUpdate,
    CheckForUpdate,
    UpdateChecked(Result<Option<Ready>, String>),
    InstallUpdate,
    /// The installer gave up without closing this app.
    UpdateFailed(String),
    Shutdown(Sender<()>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    Local,
    Cloud,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Connection {
    #[default]
    Searching,
    Connected(Via),
    NoPlayers,
    LoginRequired,
    Failed(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Login {
    /// No developer credentials in the settings file.
    #[default]
    NotConfigured,
    SignedOut,
    WaitingForBrowser,
    SignedIn,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Streaming {
    #[default]
    Off,
    /// Sonos was told to play but has not fetched audio yet.
    Connecting,
    Live,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Update {
    #[default]
    None,
    /// Because the user asked; automatic checks are silent.
    Checking,
    UpToDate,
    /// Downloaded and verified.
    Ready(String),
    Installing,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub connection: Connection,
    pub groups: Vec<Group>,
    /// Coordinator of the selected group.
    pub selected: Option<String>,
    pub sources: Vec<Source>,
    pub source: Option<Source>,
    /// Id of the output the system plays to.
    pub default_output: Option<String>,
    pub mute_here: bool,
    pub streaming: Streaming,
    pub level: f32,
    pub login: Login,
    pub notice: Option<String>,
    pub update: Update,
    pub auto_update: bool,
    /// Set once when a page should be opened in the browser.
    pub open_url: Option<String>,
}

/// How the status line should look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Good,
    Attention,
    Quiet,
}

impl Snapshot {
    pub fn is_streaming(&self) -> bool {
        self.streaming != Streaming::Off
    }

    pub fn can_start(&self) -> bool {
        self.source.is_some() && self.selected.is_some()
    }

    pub fn has_virtual_device(&self) -> bool {
        self.sources.iter().any(|s| s.kind == Kind::Virtual)
    }

    pub fn source_is(&self, kind: Kind) -> bool {
        self.source.as_ref().is_some_and(|s| s.kind == kind)
    }

    /// The device the system plays to while the virtual device is the chosen source.
    /// Nothing is heard on Sonos until the system plays to the virtual device.
    pub fn playing_elsewhere(&self) -> Option<&Source> {
        self.sources
            .iter()
            .find(|s| self.default_output.as_ref() == Some(&s.id))
            .filter(|s| self.source_is(Kind::Virtual) && self.source.as_ref() != Some(*s))
    }

    /// The line under the app's name.
    pub fn status(&self) -> (Tone, String) {
        let (tone, text) = match (&self.connection, self.streaming) {
            (_, Streaming::Live) => (Tone::Good, "Streaming to Sonos"),
            (_, Streaming::Connecting) => (Tone::Attention, "Waiting for Sonos to connect…"),
            (Connection::Searching, _) => (Tone::Quiet, "Looking for Sonos…"),
            (Connection::Connected(via), _) => {
                let rooms: usize = self.groups.iter().map(|g| g.members.len()).sum();
                let suffix = if *via == Via::Cloud {
                    " via your account"
                } else {
                    ""
                };
                let plural = if rooms == 1 { "" } else { "s" };
                let text = format!("Connected to {rooms} room{plural}{suffix}");
                return (Tone::Good, text);
            }
            (Connection::NoPlayers, _) => (Tone::Attention, "No Sonos found"),
            (Connection::LoginRequired, _) => (Tone::Attention, "Sign-in required"),
            (Connection::Failed(_), _) => (Tone::Attention, "Connection problem"),
        };
        (tone, text.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: &str, kind: Kind) -> Source {
        Source {
            id: id.into(),
            name: id.into(),
            kind,
        }
    }

    fn with_sources(chosen: &Source, output: &str) -> Snapshot {
        Snapshot {
            sources: vec![
                source("speakers", Kind::Output),
                source("virtual", Kind::Virtual),
            ],
            source: Some(chosen.clone()),
            default_output: Some(output.into()),
            ..Snapshot::default()
        }
    }

    #[test]
    fn warns_when_sound_goes_past_the_virtual_device() {
        let state = with_sources(&source("virtual", Kind::Virtual), "speakers");
        assert_eq!(
            state.playing_elsewhere().map(|s| s.id.as_str()),
            Some("speakers")
        );
    }

    #[test]
    fn no_warning_when_the_virtual_device_is_the_output() {
        let state = with_sources(&source("virtual", Kind::Virtual), "virtual");
        assert_eq!(state.playing_elsewhere(), None);
    }

    #[test]
    fn no_warning_when_capturing_the_speakers_themselves() {
        let state = with_sources(&source("speakers", Kind::Output), "speakers");
        assert_eq!(state.playing_elsewhere(), None);
    }

    #[test]
    fn starting_needs_a_source_and_a_room() {
        let mut state = with_sources(&source("virtual", Kind::Virtual), "virtual");
        assert!(!state.can_start());
        state.selected = Some("room".into());
        assert!(state.can_start());
        state.source = None;
        assert!(!state.can_start());
    }

    #[test]
    fn the_status_line_puts_streaming_before_the_connection() {
        let mut state = Snapshot {
            connection: Connection::Connected(Via::Local),
            ..Snapshot::default()
        };
        assert_eq!(state.status(), (Tone::Good, "Connected to 0 rooms".into()));
        state.streaming = Streaming::Connecting;
        assert_eq!(state.status().0, Tone::Attention);
        state.connection = Connection::NoPlayers;
        state.streaming = Streaming::Live;
        assert_eq!(state.status(), (Tone::Good, "Streaming to Sonos".into()));
    }
}
