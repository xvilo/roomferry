//! Takes the place of the updater in the Mac App Store version, which the store updates.

mod version;

pub use self::version::Version;

/// Never made here.
#[derive(Clone, Debug)]
pub struct Ready {
    pub version: Version,
}

impl Ready {
    pub fn install(&self, _show: bool) -> anyhow::Result<()> {
        anyhow::bail!("the App Store installs updates")
    }
}

pub fn supported() -> bool {
    false
}

pub fn fetch(_than: Version) -> anyhow::Result<Option<Ready>> {
    Ok(None)
}
