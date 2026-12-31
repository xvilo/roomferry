#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Whatever output the system is using, followed when it changes.
    System,
    /// Sound sent here is not audible on this computer.
    Virtual,
    /// A real output such as speakers.
    Output,
}

/// Something whose audio can be captured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub kind: Kind,
}

/// How this OS provides a virtual audio device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    /// The app creates it on demand.
    BuiltIn,
    /// Not needed: all sound can be captured without one. A driver can be added.
    Optional,
    /// A driver has to be installed once.
    NeedsDriver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverInstall {
    Ready,
    NeedsRestart,
    /// The user has to get it from [`setup_url`].
    NotAvailable,
}

/// Virtual devices people install to route audio, best first.
const ROUTING: &[&str] = &[
    "roomferry",
    "cable input",
    "blackhole 2ch",
    "blackhole",
    "vb-audio",
    "voicemeeter",
    "virtual cable",
];

/// Virtual devices that come along with other software. Not picked unless asked for.
const INCIDENTAL: &[&str] = &["virtual audio", "steam streaming speakers"];

fn position(list: &[&str], name: &str) -> Option<usize> {
    let name = name.to_lowercase();
    list.iter().position(|v| name.contains(v))
}

pub(crate) fn kind_of(name: &str) -> Kind {
    if position(ROUTING, name)
        .or(position(INCIDENTAL, name))
        .is_some()
    {
        Kind::Virtual
    } else {
        Kind::Output
    }
}

/// Sort key that lists the most useful sources first.
pub(crate) fn order(source: &Source) -> (usize, String) {
    let rank = match source.kind {
        Kind::Virtual => position(ROUTING, &source.name).unwrap_or(ROUTING.len() + 1),
        Kind::System => ROUTING.len(),
        Kind::Output => ROUTING.len() + 2,
    };
    (rank, source.name.to_lowercase())
}

/// The source to use: `wanted` if it still exists, else an installed virtual cable,
/// else the system's own sound.
pub fn prefer<'a>(sources: &'a [Source], wanted: Option<&str>) -> Option<&'a Source> {
    sources
        .iter()
        .find(|s| Some(s.id.as_str()) == wanted)
        .or_else(|| {
            sources
                .iter()
                .filter(|s| s.kind != Kind::Output)
                .min_by_key(|s| order(s))
        })
}

/// Where to get a virtual audio driver on this OS.
pub fn setup_url() -> &'static str {
    if cfg!(target_os = "macos") {
        "https://existential.audio/blackhole/"
    } else {
        "https://vb-audio.com/Cable/"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(name: &str) -> Source {
        Source {
            id: name.into(),
            name: name.into(),
            kind: kind_of(name),
        }
    }

    #[test]
    fn prefers_saved_then_cable_then_system() {
        let system = Source {
            id: "system".into(),
            name: "This computer".into(),
            kind: Kind::System,
        };
        let speakers = source("Speakers (Realtek)");
        let steam = source("Speakers (Steam Streaming Speakers)");
        let cable = source("CABLE Input (VB-Audio Virtual Cable)");
        let all = [
            speakers.clone(),
            steam.clone(),
            system.clone(),
            cable.clone(),
        ];
        assert_eq!(prefer(&all, None), Some(&cable));
        assert_eq!(prefer(&all, Some(&speakers.id)), Some(&speakers));
        assert_eq!(prefer(&all, Some("gone")), Some(&cable));
        // A clean Windows, with or without Steam.
        assert_eq!(prefer(&all[..3], None), Some(&system));
        assert_eq!(prefer(&all[..1], None), None);
    }
}
