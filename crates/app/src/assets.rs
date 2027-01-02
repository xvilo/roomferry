use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

pub struct Assets;

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] =
            &[$((concat!("icons/", $name, ".svg"), include_bytes!(concat!("../assets/", $name, ".svg")))),*];
    };
}

icons!(
    "check", "chevron", "close", "group", "mute", "power", "settings", "volume"
);

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, data)| Cow::Borrowed(*data)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(n, _)| n.starts_with(path))
            .map(|(n, _)| (*n).into())
            .collect())
    }
}
