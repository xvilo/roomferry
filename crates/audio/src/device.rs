/// Something whose audio can be captured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub name: String,
    /// Sound sent here is not audible on this computer.
    pub is_virtual: bool,
}

/// How this OS provides a virtual audio device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    /// The app creates it on demand.
    BuiltIn,
    /// A driver has to be installed once.
    NeedsDriver,
}

/// Known virtual playback devices, best first.
const VIRTUAL: &[&str] = &[
    "roomcast",
    "cable input",
    "blackhole 2ch",
    "blackhole",
    "vb-audio",
    "voicemeeter",
    "virtual cable",
    "virtual audio",
    "steam streaming speakers",
];

pub(crate) fn virtual_rank(name: &str) -> Option<usize> {
    let name = name.to_lowercase();
    VIRTUAL.iter().position(|v| name.contains(v))
}

/// The source to use: `wanted` if it still exists, else the best virtual device.
pub fn prefer<'a>(sources: &'a [Source], wanted: Option<&str>) -> Option<&'a Source> {
    sources
        .iter()
        .find(|s| Some(s.id.as_str()) == wanted)
        .or_else(|| {
            sources
                .iter()
                .filter(|s| s.is_virtual)
                .min_by_key(|s| virtual_rank(&s.name).unwrap_or(usize::MAX))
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
            is_virtual: virtual_rank(name).is_some(),
        }
    }

    #[test]
    fn prefers_saved_then_best_virtual() {
        let all = [
            source("Speakers (Realtek)"),
            source("Speakers (Steam Streaming Speakers)"),
            source("CABLE Input (VB-Audio Virtual Cable)"),
        ];
        assert_eq!(prefer(&all, None).unwrap().name, all[2].name);
        assert_eq!(
            prefer(&all, Some("Speakers (Realtek)")).unwrap().name,
            all[0].name
        );
        assert_eq!(prefer(&all, Some("gone")).unwrap().name, all[2].name);
        assert_eq!(prefer(&all[..1], None), None);
    }
}
