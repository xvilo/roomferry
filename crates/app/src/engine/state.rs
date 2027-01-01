//! What the UI sends to the engine and what it gets back to draw.

use crossbeam_channel::Sender;
use roomferry_audio::{DriverInstall, Source};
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
