//! Reads which rooms exist and how they are grouped from what a player reports.

use crate::{Error, Group, PlayState, Player, Result};

pub(super) fn parse(xml: &str, household: &str) -> Result<Vec<Group>> {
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
        let groups = parse(xml, "hh").unwrap();
        assert_eq!(groups[0].name(), "Beam");
        assert_eq!(groups[1].name(), "Kitchen + Attic");
        assert_eq!(groups.len(), 2);
    }
}
