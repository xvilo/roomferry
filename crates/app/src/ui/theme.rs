//! The colours of the pop-up, light and dark.

use gpui::{Hsla, Window, WindowAppearance, rgb};

pub(super) struct Theme {
    pub(super) background: Hsla,
    pub(super) card: Hsla,
    pub(super) hover: Hsla,
    pub(super) border: Hsla,
    pub(super) text: Hsla,
    pub(super) muted: Hsla,
    pub(super) accent: Hsla,
    pub(super) on_accent: Hsla,
    pub(super) live: Hsla,
    pub(super) warning: Hsla,
}

impl Theme {
    pub(super) fn of(window: &Window) -> Self {
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let c = |light: u32, dark_value: u32| rgb(if dark { dark_value } else { light }).into();
        Self {
            background: c(0xf6f6f7, 0x1d1e20),
            card: c(0xffffff, 0x292a2d),
            hover: c(0xececef, 0x36373b),
            border: c(0xdcdce0, 0x3a3b3f),
            text: c(0x1b1c1e, 0xf1f1f3),
            muted: c(0x63666d, 0xa3a6ad),
            accent: c(0x2563eb, 0x5b93f8),
            on_accent: c(0xffffff, 0x0c1526),
            live: c(0x18874a, 0x43c77d),
            warning: c(0x9a5b00, 0xf0b34a),
        }
    }
}
