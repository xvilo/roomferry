use crate::Result;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Player {
    pub id: String,
    pub name: String,
    /// IP address on the LAN, when known.
    pub ip: Option<String>,
    /// Players can only be grouped within one household.
    pub household: String,
    /// The room's own volume. Only read for rooms that share a group.
    pub volume: Option<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlayState {
    Playing,
    #[default]
    Idle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub id: String,
    pub coordinator: String,
    /// Coordinator first, then the rest by name.
    pub members: Vec<Player>,
    pub volume: Option<u8>,
    pub muted: bool,
    pub state: PlayState,
}

impl Group {
    pub fn contains(&self, player: &str) -> bool {
        self.members.iter().any(|p| p.id == player)
    }

    pub fn coordinator(&self) -> Option<&Player> {
        self.members.iter().find(|p| p.id == self.coordinator)
    }

    pub fn household(&self) -> &str {
        self.members.first().map_or("", |p| &p.household)
    }

    pub fn name(&self) -> String {
        let names: Vec<_> = self.members.iter().map(|p| p.name.as_str()).collect();
        names.join(" + ")
    }

    pub(crate) fn sort_members(&mut self) {
        let coordinator = self.coordinator.clone();
        self.members
            .sort_by_key(|p| (p.id != coordinator, p.name.to_lowercase()));
    }
}

/// Everything the app needs from a Sonos system. Calls block.
pub trait Backend: Send {
    /// Every group with its rooms, read fresh. Rooms that share a group come with
    /// their own volume.
    fn groups(&mut self) -> Result<Vec<Group>>;
    /// Move `player` into `group`. `from` is the group it is in now.
    fn join(&mut self, player: &Player, from: &Group, group: &Group) -> Result<()>;
    /// Split `player` out of `group`. Audio continues on the remaining rooms.
    fn leave(&mut self, player: &Player, group: &Group) -> Result<()>;
    /// Move all rooms of `group` together, keeping the balance between them.
    fn set_volume(&mut self, group: &Group, volume: u8) -> Result<()>;
    /// Set one room, which changes its balance with the rest of its group.
    fn set_player_volume(&mut self, player: &Player, volume: u8) -> Result<()>;
    /// Mute or unmute all rooms of `group`.
    fn set_muted(&mut self, group: &Group, muted: bool) -> Result<()>;
    /// Make `group` play the WAV stream at `url`, which its players fetch themselves.
    /// `title` is what the Sonos app shows.
    fn play_stream(&mut self, group: &Group, url: &str, title: &str) -> Result<()>;
    /// Stop our stream and, where possible, put back the source it replaced.
    fn stop_stream(&mut self, group: &Group, url: &str) -> Result<()>;
    /// Whether `group` still has `url` loaded. `None` when the backend can't tell.
    fn is_current(&mut self, group: &Group, url: &str) -> Result<Option<bool>>;
}
