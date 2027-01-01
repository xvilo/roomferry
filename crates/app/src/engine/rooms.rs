//! Which rooms there are, how they are grouped and how loud they play.

use std::time::{Duration, Instant};

use roomferry_sonos::{Backend, Error, Group};

use super::{Connection, Handled, Via, Worker, text};
use crate::config::secrets;

/// How soon after a volume change to read back what the rooms made of it.
const SETTLE: Duration = Duration::from_millis(400);

/// The group with the room `wanted` in it, or else the first one.
fn group_to_select<'a>(groups: &'a [Group], wanted: Option<&str>) -> Option<&'a Group> {
    wanted
        .and_then(|id| groups.iter().find(|g| g.contains(id)))
        .or(groups.first())
}

impl Worker {
    pub(super) fn backend(&mut self) -> &mut dyn Backend {
        match (&mut self.cloud, self.via) {
            (Some(cloud), Via::Cloud) => cloud,
            _ => &mut self.local,
        }
    }

    pub(super) fn fetch_groups(&mut self) -> Result<Vec<Group>, Error> {
        // Local control is faster and private, so prefer it and keep checking for it.
        let try_local = self.via == Via::Local || Instant::now() >= self.next_local_try;
        let mut local_error = None;
        if try_local && !(self.via == Via::Cloud && self.live.is_some()) {
            self.next_local_try = Instant::now() + Duration::from_secs(60);
            match self.local.groups() {
                Ok(groups) => {
                    self.via = Via::Local;
                    return Ok(groups);
                }
                Err(e) => local_error = Some(e),
            }
        }
        let Some(cloud) = &mut self.cloud else {
            return Err(local_error.unwrap_or(Error::NoPlayers));
        };
        match cloud.groups() {
            Ok(groups) => {
                self.via = Via::Cloud;
                Ok(groups)
            }
            Err(Error::LoginRequired) => {
                secrets::clear();
                self.cloud = None;
                self.via = Via::Local;
                self.update_login_state();
                Err(Error::LoginRequired)
            }
            Err(e) => Err(e),
        }
    }

    pub(super) fn poll(&mut self) {
        let result = self.fetch_groups();
        let mut interval = if self.via == Via::Cloud { 10 } else { 3 };
        match result {
            Ok(groups) => {
                self.state.connection = Connection::Connected(self.via);
                self.state.groups = groups;
                self.keep_selection();
            }
            Err(e) => {
                interval = 8;
                log::warn!("poll: {e}");
                self.state.connection = match e {
                    Error::NoPlayers => Connection::NoPlayers,
                    Error::LoginRequired => Connection::LoginRequired,
                    e => Connection::Failed(e.to_string()),
                };
                // Keep the list through a hiccup while audio is running.
                if self.live.is_none() {
                    self.state.groups.clear();
                    self.state.selected = None;
                }
            }
        }
        self.check_still_ours();
        self.state.default_output = roomferry_audio::default_output();
        self.next_poll = Instant::now() + Duration::from_secs(interval);
    }

    pub(super) fn keep_selection(&mut self) {
        let wanted = self
            .live
            .as_ref()
            .map(|l| &l.room)
            .or(self.state.selected.as_ref())
            .or(self.config.room.as_ref());
        let group = group_to_select(&self.state.groups, wanted.map(String::as_str));
        self.state.selected = group.map(|g| g.coordinator.clone());
    }

    pub(super) fn group_with(&self, player: &str) -> Option<Group> {
        self.state
            .groups
            .iter()
            .find(|g| g.contains(player))
            .cloned()
    }

    pub(super) fn with_group(
        &mut self,
        id: &str,
        f: impl FnOnce(&mut dyn Backend, &Group) -> roomferry_sonos::Result<()>,
    ) -> Result<(), String> {
        let group = self.state.groups.iter().find(|g| g.id == id).cloned();
        let group = group.ok_or("That group just changed; try again.")?;
        f(self.backend(), &group).map_err(text)
    }

    pub(super) fn select(&mut self, player: &str) -> Result<(), String> {
        let group = self
            .group_with(player)
            .ok_or("That room is no longer available.")?;
        let moved = self
            .live
            .as_ref()
            .is_some_and(|l| l.room != group.coordinator);
        self.state.selected = Some(group.coordinator.clone());
        let room = self.state.selected.clone();
        self.remember(|c| c.room = room.clone());
        if moved {
            self.stop();
            self.start_stream()?;
        }
        Ok(())
    }

    pub(super) fn join(&mut self, player: &str, group: &str) -> Result<(), String> {
        let from = self
            .group_with(player)
            .ok_or("That room is no longer available.")?;
        let to = self.state.groups.iter().find(|g| g.id == group).cloned();
        let to = to.ok_or("That group just changed; try again.")?;
        if from.id == to.id {
            return Ok(());
        }
        let moving = from
            .members
            .iter()
            .find(|p| p.id == player)
            .unwrap()
            .clone();
        // Moving the only room we play on: the other group's music wins.
        if from.members.len() == 1 && self.live.as_ref().is_some_and(|l| l.room == player) {
            self.stop();
            self.state.selected = Some(to.coordinator.clone());
        }
        let result = self.backend().join(&moving, &from, &to).map_err(text);
        self.after_regroup(&from, player);
        result
    }

    pub(super) fn leave(&mut self, player: &str) -> Result<(), String> {
        let from = self
            .group_with(player)
            .ok_or("That room is no longer available.")?;
        if from.members.len() < 2 {
            return Ok(());
        }
        let leaving = from
            .members
            .iter()
            .find(|p| p.id == player)
            .unwrap()
            .clone();
        let result = self.backend().leave(&leaving, &from).map_err(text);
        self.after_regroup(&from, player);
        result
    }

    /// Follow the audio if its coordinator just left the group.
    pub(super) fn after_regroup(&mut self, from: &Group, moved: &str) {
        // Players need a moment before the topology they report is up to date.
        std::thread::sleep(Duration::from_millis(400));
        if from.coordinator == moved
            && let Some(heir) = from.members.iter().find(|p| p.id != moved)
        {
            if let Some(live) = self.live.as_mut().filter(|l| l.room == moved) {
                live.room = heir.id.clone();
            }
            if self.state.selected.as_deref() == Some(moved) {
                self.state.selected = Some(heir.id.clone());
            }
        }
        self.poll();
    }

    pub(super) fn set_volume(&mut self, group: &str, volume: u8) -> Handled {
        if let Some(g) = self.state.groups.iter_mut().find(|g| g.id == group) {
            g.volume = Some(volume);
        }
        self.next_poll = self.next_poll.min(Instant::now() + SETTLE);
        self.with_group(group, |b, g| b.set_volume(g, volume))
    }

    pub(super) fn set_player_volume(&mut self, player: &str, volume: u8) -> Handled {
        let members = self.state.groups.iter_mut().flat_map(|g| &mut g.members);
        let Some(found) = members.into_iter().find(|p| p.id == player) else {
            return Err("That room is no longer available.".into());
        };
        found.volume = Some(volume);
        let found = found.clone();
        self.next_poll = self.next_poll.min(Instant::now() + SETTLE);
        self.backend()
            .set_player_volume(&found, volume)
            .map_err(text)
    }

    pub(super) fn set_muted(&mut self, group: &str, muted: bool) -> Handled {
        if let Some(g) = self.state.groups.iter_mut().find(|g| g.id == group) {
            g.muted = muted;
        }
        self.with_group(group, |b, g| b.set_muted(g, muted))
    }
}

#[cfg(test)]
mod tests {
    use crate::engine::{
        Command,
        tests::{Household, group_of, id},
    };

    #[test]
    fn the_wanted_room_decides_the_group_even_when_it_is_not_the_coordinator() {
        let home = Household::start(&["A", "B", "C"]);
        group_a_and_b(&home);
        let state = home.engine.snapshot();
        let select =
            |wanted| super::group_to_select(&state.groups, wanted).map(|g| g.coordinator.clone());
        let (a, b) = (id(&state, "A"), id(&state, "B"));
        assert_eq!(select(Some(b.as_str())), Some(a));
        assert_eq!(
            select(Some("gone")),
            Some(state.groups[0].coordinator.clone())
        );
        assert_eq!(select(None), Some(state.groups[0].coordinator.clone()));
        assert!(super::group_to_select(&[], Some(b.as_str())).is_none());
    }

    fn volume_on_sonos(home: &Household, room: &str) -> Option<u8> {
        let groups = home.on_sonos();
        let mut players = groups.iter().flat_map(|g| &g.members);
        players.find(|p| p.name == room).unwrap().volume
    }

    /// Puts B in A's group and returns the ids of A, B and the group.
    fn group_a_and_b(home: &Household) -> (String, String, String) {
        let state = home.engine.snapshot();
        let (a, b, group) = (id(&state, "A"), id(&state, "B"), group_of(&state, "A").id);
        home.send(Command::Join {
            player: b.clone(),
            group: group.clone(),
        });
        let state = home.wait("grouping", |s| group_of(s, "A").members.len() == 2);
        (a, b, group_of(&state, "A").id)
    }

    #[test]
    fn a_room_in_a_group_has_its_own_volume() {
        let home = Household::start(&["A", "B"]);
        let (_, b, _) = group_a_and_b(&home);
        home.send(Command::PlayerVolume {
            player: b,
            volume: 41,
        });
        home.wait("room volume", |_| volume_on_sonos(&home, "B") == Some(41));
        assert_ne!(volume_on_sonos(&home, "A"), Some(41));
    }

    #[test]
    fn group_volume_and_mute_reach_sonos() {
        let home = Household::start(&["A"]);
        let group = group_of(&home.engine.snapshot(), "A").id;
        home.send(Command::Volume {
            group: group.clone(),
            volume: 63,
        });
        home.send(Command::Mute { group, muted: true });
        home.wait("volume and mute", |_| {
            let group = &home.on_sonos()[0];
            (group.volume, group.muted) == (Some(63), true)
        });
    }

    #[test]
    fn the_selection_follows_the_rooms_that_stay() {
        let home = Household::start(&["A", "B"]);
        let (a, b, _) = group_a_and_b(&home);
        home.send(Command::Select(a.clone()));
        home.wait("selection", |s| s.selected.as_deref() == Some(a.as_str()));
        home.send(Command::Leave { player: a });
        let state = home.wait("ungrouping", |s| s.groups.len() == 2);
        assert_eq!(state.selected.as_deref(), Some(b.as_str()));
    }

    #[test]
    fn a_room_that_is_gone_is_reported() {
        let home = Household::start(&["A"]);
        home.send(Command::PlayerVolume {
            player: "gone".into(),
            volume: 10,
        });
        home.wait("a notice", |s| {
            s.notice.as_deref() == Some("That room is no longer available.")
        });
    }
}
