use std::{collections::HashMap, time::Duration};

use crate::{
    Backend, Error, Found, Group, PlayState, Player, Result, discover,
    soap::{self, Service, call, escape},
};

/// UPnP control over the LAN.
pub struct LocalBackend {
    agent: ureq::Agent,
    /// One entry point per household, tried in order.
    known: Vec<Found>,
    /// Player id to `host:port`, from the last topology.
    hosts: HashMap<String, String>,
    /// Fixed `host:port` list that replaces discovery.
    fixed: Vec<String>,
    /// Source each coordinator had before we took over: (uri, metadata).
    previous: HashMap<String, (String, String)>,
}

impl LocalBackend {
    /// `fixed` lists players by `host[:port]`; when empty, SSDP discovery is used.
    pub fn new(fixed: Vec<String>) -> Self {
        let fixed = fixed
            .into_iter()
            .map(|h| {
                if h.contains(':') {
                    h
                } else {
                    format!("{h}:1400")
                }
            })
            .collect();
        Self {
            agent: crate::agent(4000),
            known: Vec::new(),
            hosts: HashMap::new(),
            fixed,
            previous: HashMap::new(),
        }
    }

    fn find(&self) -> Vec<Found> {
        if self.fixed.is_empty() {
            return discover(Duration::from_millis(1800));
        }
        self.fixed
            .iter()
            .map(|host| Found {
                host: host.clone(),
                household: String::new(),
            })
            .collect()
    }

    fn host(&self, player: &str) -> Result<&str> {
        self.hosts
            .get(player)
            .map(String::as_str)
            .ok_or_else(|| Error::Invalid("that room is no longer available".into()))
    }

    fn av(&self, player: &str, action: &str, args: &[(&str, &str)]) -> Result<soap::Reply> {
        let mut all = vec![("InstanceID", "0")];
        all.extend_from_slice(args);
        call(
            &self.agent,
            self.host(player)?,
            Service::AvTransport,
            action,
            &all,
        )
    }

    fn volume(&self, player: &str, action: &str, args: &[(&str, &str)]) -> Result<soap::Reply> {
        let mut all = vec![("InstanceID", "0")];
        all.extend_from_slice(args);
        call(
            &self.agent,
            self.host(player)?,
            Service::GroupRenderingControl,
            action,
            &all,
        )
    }

    fn player_volume(
        &self,
        player: &str,
        action: &str,
        args: &[(&str, &str)],
    ) -> Result<soap::Reply> {
        let mut all = vec![("InstanceID", "0"), ("Channel", "Master")];
        all.extend_from_slice(args);
        call(
            &self.agent,
            self.host(player)?,
            Service::RenderingControl,
            action,
            &all,
        )
    }

    fn topology(&self, found: &Found) -> Result<Vec<Group>> {
        let reply = call(
            &self.agent,
            &found.host,
            Service::ZoneGroupTopology,
            "GetZoneGroupState",
            &[],
        )?;
        let state = reply
            .get("ZoneGroupState")
            .ok_or_else(|| Error::Protocol("no ZoneGroupState".into()))?;
        parse_topology(state, &found.household)
    }

    /// Hand playback to another member so the coordinator can go without silencing the rest.
    fn delegate(&self, group: &Group, leaving: &Player) -> Result<bool> {
        if group.coordinator != leaving.id {
            return Ok(false);
        }
        let Some(heir) = group.members.iter().find(|p| p.id != leaving.id) else {
            return Ok(false);
        };
        self.av(
            &leaving.id,
            "DelegateGroupCoordinationTo",
            &[("NewCoordinator", &heir.id), ("RejoinGroup", "0")],
        )?;
        Ok(true)
    }
}

impl Backend for LocalBackend {
    fn groups(&mut self) -> Result<Vec<Group>> {
        // Try what worked last time before a full (slow) discovery.
        let mut candidates = std::mem::take(&mut self.known);
        let mut searched = candidates.is_empty();
        if searched {
            candidates = self.find();
        }
        loop {
            let mut groups: Vec<Group> = Vec::new();
            let mut known = Vec::new();
            let mut last_error = None;
            for found in &candidates {
                // Any one player describes its whole household.
                let host_ip = found.host.split(':').next();
                if self.fixed.is_empty()
                    && groups
                        .iter()
                        .flat_map(|g| &g.members)
                        .any(|p| p.ip.as_deref() == host_ip || p.household == found.household)
                {
                    known.push(found.clone());
                    continue;
                }
                match self.topology(found) {
                    Ok(more) => {
                        for group in more {
                            if !groups.iter().any(|g| g.id == group.id) {
                                groups.push(group);
                            }
                        }
                        known.push(found.clone());
                    }
                    Err(e) => {
                        log::warn!("{}: {e}", found.host);
                        last_error = Some(e);
                    }
                }
            }
            if groups.is_empty() && !searched {
                searched = true;
                candidates = self.find();
                continue;
            }
            if groups.is_empty() {
                return Err(match last_error {
                    None => Error::NoPlayers,
                    // Players answered discovery but not control: UPnP is switched off.
                    Some(Error::Network(_)) if self.fixed.is_empty() => Error::LoginRequired,
                    Some(e) => e,
                });
            }
            self.known = known;
            break Ok(self.fill_details(groups));
        }
    }

    fn join(&mut self, player: &Player, from: &Group, group: &Group) -> Result<()> {
        self.delegate(from, player)?;
        let uri = format!("x-rincon:{}", group.coordinator);
        self.av(
            &player.id,
            "SetAVTransportURI",
            &[("CurrentURI", &uri), ("CurrentURIMetaData", "")],
        )?;
        Ok(())
    }

    fn leave(&mut self, player: &Player, group: &Group) -> Result<()> {
        if !self.delegate(group, player)? {
            self.av(&player.id, "BecomeCoordinatorOfStandaloneGroup", &[])?;
        }
        Ok(())
    }

    fn set_volume(&mut self, group: &Group, volume: u8) -> Result<()> {
        // The snapshot keeps the balance between rooms when the group volume moves.
        self.volume(&group.coordinator, "SnapshotGroupVolume", &[])?;
        let volume = volume.min(100).to_string();
        self.volume(
            &group.coordinator,
            "SetGroupVolume",
            &[("DesiredVolume", &volume)],
        )?;
        Ok(())
    }

    fn set_player_volume(&mut self, player: &Player, volume: u8) -> Result<()> {
        let volume = volume.min(100).to_string();
        self.player_volume(&player.id, "SetVolume", &[("DesiredVolume", &volume)])?;
        Ok(())
    }

    fn set_muted(&mut self, group: &Group, muted: bool) -> Result<()> {
        let muted = if muted { "1" } else { "0" };
        self.volume(
            &group.coordinator,
            "SetGroupMute",
            &[("DesiredMute", muted)],
        )?;
        Ok(())
    }

    fn play_stream(&mut self, group: &Group, url: &str, title: &str) -> Result<()> {
        let id = &group.coordinator;
        if let Ok(media) = self.av(id, "GetMediaInfo", &[]) {
            let uri = media.get("CurrentURI").unwrap_or("");
            // The suffix check skips a stream of ours that an earlier run left behind.
            if !uri.is_empty()
                && !uri.ends_with("/roomferry.wav")
                && uri != url
                && !uri.starts_with("x-rincon:")
            {
                let meta = media.get("CurrentURIMetaData").unwrap_or("");
                self.previous.insert(id.clone(), (uri.into(), meta.into()));
            }
        }
        self.av(
            id,
            "SetAVTransportURI",
            &[
                ("CurrentURI", url),
                ("CurrentURIMetaData", &didl(url, title)),
            ],
        )?;
        self.av(id, "Play", &[("Speed", "1")])?;
        Ok(())
    }

    fn stop_stream(&mut self, group: &Group, url: &str) -> Result<()> {
        let id = &group.coordinator;
        // Someone may have started other music; leave that alone.
        if self.is_current(group, url)? != Some(true) {
            return Ok(());
        }
        self.av(id, "Stop", &[])?;
        if let Some((uri, meta)) = self.previous.remove(id) {
            self.av(
                id,
                "SetAVTransportURI",
                &[("CurrentURI", &uri), ("CurrentURIMetaData", &meta)],
            )?;
        }
        Ok(())
    }

    fn is_current(&mut self, group: &Group, url: &str) -> Result<Option<bool>> {
        let media = self.av(&group.coordinator, "GetMediaInfo", &[])?;
        Ok(Some(media.get("CurrentURI") == Some(url)))
    }
}

impl LocalBackend {
    fn fill_details(&mut self, parsed: Vec<Group>) -> Vec<Group> {
        self.hosts = parsed
            .iter()
            .flat_map(|g| &g.members)
            .filter_map(|p| Some((p.id.clone(), p.ip.clone()?)))
            .collect();
        let mut groups = parsed;
        for group in &mut groups {
            for player in &mut group.members {
                // `ip` carries host:port while parsing; expose the bare address.
                if let Some(ip) = &mut player.ip {
                    *ip = ip.split(':').next().unwrap_or_default().to_owned();
                }
            }
            if group.members.len() > 1 {
                for player in &mut group.members {
                    player.volume = self
                        .player_volume(&player.id, "GetVolume", &[])
                        .ok()
                        .and_then(|r| r.get("CurrentVolume")?.parse().ok());
                }
            }
            let id = group.coordinator.clone();
            group.volume = self
                .volume(&id, "GetGroupVolume", &[])
                .ok()
                .and_then(|r| r.get("CurrentVolume")?.parse().ok());
            group.muted = self
                .volume(&id, "GetGroupMute", &[])
                .is_ok_and(|r| r.get("CurrentMute") == Some("1"));
            if let Ok(info) = self.av(&id, "GetTransportInfo", &[])
                && let Some("PLAYING" | "TRANSITIONING") = info.get("CurrentTransportState")
            {
                group.state = PlayState::Playing;
            }
        }
        groups
    }
}

fn didl(url: &str, title: &str) -> String {
    format!(
        "<DIDL-Lite xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\" xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\"><item id=\"roomferry\" parentID=\"0\" restricted=\"1\"><dc:title>{}</dc:title><upnp:class>object.item.audioItem.musicTrack</upnp:class><res protocolInfo=\"http-get:*:audio/wav:*\">{}</res></item></DIDL-Lite>",
        escape(title),
        escape(url)
    )
}

fn parse_topology(xml: &str, household: &str) -> Result<Vec<Group>> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| Error::Protocol(e.to_string()))?;
    let mut groups = Vec::new();
    for node in doc.descendants().filter(|n| n.has_tag_name("ZoneGroup")) {
        let mut group = Group {
            id: node.attribute("ID").unwrap_or_default().into(),
            coordinator: node.attribute("Coordinator").unwrap_or_default().into(),
            members: Vec::new(),
            volume: None,
            muted: false,
            state: PlayState::Idle,
        };
        for member in node
            .children()
            .filter(|n| n.has_tag_name("ZoneGroupMember"))
        {
            // Hidden members are the second half of a stereo pair, a Sub, a Boost, etc.
            // Surrounds are nested `Satellite` elements and never reach this loop.
            if member.attribute("Invisible") == Some("1") {
                continue;
            }
            let (Some(id), Some(location)) =
                (member.attribute("UUID"), member.attribute("Location"))
            else {
                continue;
            };
            group.members.push(Player {
                id: id.into(),
                name: member.attribute("ZoneName").unwrap_or("Sonos").into(),
                ip: location
                    .strip_prefix("http://")
                    .and_then(|l| l.split('/').next())
                    .map(Into::into),
                household: household.into(),
                volume: None,
            });
        }
        if !group.members.is_empty() {
            group.sort_members();
            groups.push(group);
        }
    }
    groups.sort_by_key(|g| g.name().to_lowercase());
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topology_hides_bonded_speakers_and_puts_coordinator_first() {
        let xml = r#"<ZoneGroupState><ZoneGroups>
          <ZoneGroup Coordinator="B" ID="B:1">
            <ZoneGroupMember UUID="A" Location="http://10.0.0.1:1400/x.xml" ZoneName="Attic"/>
            <ZoneGroupMember UUID="B" Location="http://10.0.0.2:1400/x.xml" ZoneName="Kitchen"/>
            <ZoneGroupMember UUID="C" Location="http://10.0.0.3:1400/x.xml" ZoneName="Kitchen" Invisible="1"/>
          </ZoneGroup>
          <ZoneGroup Coordinator="D" ID="D:1">
            <ZoneGroupMember UUID="D" Location="http://10.0.0.4:1400/x.xml" ZoneName="Beam">
              <Satellite UUID="E" Location="http://10.0.0.5:1400/x.xml" ZoneName="Beam" Invisible="1"/>
            </ZoneGroupMember>
          </ZoneGroup></ZoneGroups><VanishedDevices/></ZoneGroupState>"#;
        let groups = parse_topology(xml, "hh").unwrap();
        assert_eq!(groups[0].name(), "Beam");
        assert_eq!(groups[1].name(), "Kitchen + Attic");
        assert_eq!(groups.len(), 2);
    }

    #[test]
    fn didl_is_valid_xml() {
        let didl = didl("http://h/s?a=1&b=2", "Tom & <Jerry>");
        roxmltree::Document::parse(&didl).unwrap();
    }
}

#[cfg(test)]
mod household_tests {
    use super::*;
    use crate::mock::MockHousehold;

    fn group_of<'a>(groups: &'a [Group], room: &str) -> &'a Group {
        groups
            .iter()
            .find(|g| g.members.iter().any(|p| p.name == room))
            .unwrap()
    }

    fn player(groups: &[Group], room: &str) -> Player {
        let group = group_of(groups, room);
        group
            .members
            .iter()
            .find(|p| p.name == room)
            .unwrap()
            .clone()
    }

    #[test]
    fn coordinator_can_leave_while_the_stream_plays_on() {
        let house = MockHousehold::start(&["A", "B", "C"]).unwrap();
        let mut sonos = LocalBackend::new(house.hosts());
        let groups = sonos.groups().unwrap();
        assert_eq!(groups.len(), 3);

        let (a, b) = (player(&groups, "A"), player(&groups, "B"));
        sonos
            .join(&b, group_of(&groups, "B"), group_of(&groups, "A"))
            .unwrap();
        let groups = sonos.groups().unwrap();
        assert_eq!(group_of(&groups, "A").name(), "A + B");

        let url = "http://127.0.0.1:1/none.wav";
        sonos.play_stream(group_of(&groups, "A"), url, "t").unwrap();
        sonos.leave(&a, group_of(&groups, "A")).unwrap();
        let groups = sonos.groups().unwrap();
        assert_eq!(groups.len(), 3);
        assert_eq!(
            sonos.is_current(group_of(&groups, "B"), url).unwrap(),
            Some(true)
        );
        assert_eq!(
            sonos.is_current(group_of(&groups, "A"), url).unwrap(),
            Some(false)
        );
    }

    #[test]
    fn stopping_restores_the_previous_source() {
        let house = MockHousehold::start(&["A"]).unwrap();
        let mut sonos = LocalBackend::new(house.hosts());
        let groups = sonos.groups().unwrap();
        let before = house.uri("A");
        let url = "http://127.0.0.1:1/none.wav";
        sonos.play_stream(&groups[0], url, "t").unwrap();
        assert_eq!(house.uri("A"), url);
        sonos.stop_stream(&groups[0], url).unwrap();
        assert_eq!(house.uri("A"), before);
    }

    #[test]
    fn refusal_asks_for_login() {
        let house = MockHousehold::start(&["A"]).unwrap();
        house
            .locked
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let result = LocalBackend::new(house.hosts()).groups();
        assert!(matches!(result, Err(Error::LoginRequired)));
    }

    #[test]
    fn volume_and_mute_round_trip() {
        let house = MockHousehold::start(&["A"]).unwrap();
        let mut sonos = LocalBackend::new(house.hosts());
        let groups = sonos.groups().unwrap();
        sonos.set_volume(&groups[0], 63).unwrap();
        sonos.set_muted(&groups[0], true).unwrap();
        let groups = sonos.groups().unwrap();
        assert_eq!((groups[0].volume, groups[0].muted), (Some(63), true));
    }

    #[test]
    fn rooms_in_a_group_have_their_own_volume() {
        let house = MockHousehold::start(&["A", "B"]).unwrap();
        let mut sonos = LocalBackend::new(house.hosts());
        let groups = sonos.groups().unwrap();
        assert_eq!(player(&groups, "B").volume, None);
        sonos
            .join(
                &player(&groups, "B"),
                group_of(&groups, "B"),
                group_of(&groups, "A"),
            )
            .unwrap();
        let groups = sonos.groups().unwrap();
        sonos.set_player_volume(&player(&groups, "B"), 41).unwrap();
        let groups = sonos.groups().unwrap();
        assert_eq!(player(&groups, "B").volume, Some(41));
        assert_ne!(player(&groups, "A").volume, Some(41));
    }
}
