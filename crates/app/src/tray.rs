use std::sync::Arc;

#[cfg(target_os = "macos")]
use gpui::px;
use gpui::{App, Pixels};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

use crate::{
    engine::{Connection, Snapshot, Streaming},
    update,
};

#[derive(Clone, Copy, Debug)]
pub enum TrayAction {
    Toggle,
    Open,
    CheckForUpdate,
    ToggleAutoUpdate,
    Quit,
}

pub struct Tray {
    icon: TrayIcon,
    auto_update: CheckMenuItem,
    shown: Option<(u32, String)>,
}

impl Tray {
    /// Must run on the main thread after the app has launched.
    pub fn new(_cx: &App, actions: async_channel::Sender<TrayAction>) -> anyhow::Result<Self> {
        let menu = Menu::new();
        let open = MenuItem::new("Open RoomFerry", true, None);
        let quit = MenuItem::new("Quit", true, None);
        let check = MenuItem::new("Check for updates", true, None);
        let auto_update = CheckMenuItem::new("Update automatically", true, true, None);
        menu.append(&open)?;
        if update::supported() {
            let line = PredefinedMenuItem::separator;
            menu.append_items(&[&line(), &check, &auto_update, &line()])?;
        }
        menu.append(&quit)?;
        let (quit_id, check_id, auto_id) = (
            quit.id().clone(),
            check.id().clone(),
            auto_update.id().clone(),
        );
        let from_menu = actions.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let _ = from_menu.try_send(if event.id == quit_id {
                TrayAction::Quit
            } else if event.id == check_id {
                TrayAction::CheckForUpdate
            } else if event.id == auto_id {
                TrayAction::ToggleAutoUpdate
            } else {
                TrayAction::Open
            });
        })));
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = actions.try_send(TrayAction::Toggle);
            }
        }));
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("RoomFerry")
            .with_icon(draw(IDLE)?)
            .build()?;
        Ok(Self {
            icon,
            auto_update,
            shown: None,
        })
    }

    /// Asks where the middle of the icon is, from the left of the primary display.
    /// `None` where the pop-up has a fixed corner instead.
    pub fn anchor(&self) -> impl Fn() -> Option<Pixels> + 'static {
        #[cfg(target_os = "macos")]
        let icon = self.icon.clone();
        move || {
            #[cfg(target_os = "macos")]
            {
                let main_thread = objc2::MainThreadMarker::new()?;
                let frame = icon
                    .ns_status_item()?
                    .button(main_thread)?
                    .window()?
                    .frame();
                Some(px((frame.origin.x + frame.size.width / 2.) as f32))
            }
            #[cfg(not(target_os = "macos"))]
            None
        }
    }

    pub fn update(&mut self, state: &Snapshot) {
        if self.auto_update.is_checked() != state.auto_update {
            self.auto_update.set_checked(state.auto_update);
        }
        let (color, status) = match (&state.streaming, &state.connection) {
            (Streaming::Live, _) => (LIVE, "Streaming to Sonos"),
            (Streaming::Connecting, _) => (LIVE, "Connecting to Sonos"),
            (_, Connection::Connected(_)) => (READY, "Connected"),
            (_, Connection::Searching) => (IDLE, "Looking for Sonos"),
            (_, Connection::LoginRequired) => (IDLE, "Sign-in required"),
            _ => (IDLE, "Not connected"),
        };
        let shown = Some((color, format!("RoomFerry: {status}")));
        if self.shown != shown {
            self.shown = shown;
            let _ = self.icon.set_icon(draw(color).ok());
            let _ = self.icon.set_tooltip(self.shown.as_ref().map(|s| &s.1));
        }
    }
}

const IDLE: u32 = 0x7a7f87;
const READY: u32 = 0x3b82f6;
const LIVE: u32 = 0x22a55b;

/// A white speaker with sound waves on a coloured tile; readable on light and dark bars.
fn draw(color: u32) -> anyhow::Result<Icon> {
    const SIZE: u32 = 32;
    const SAMPLES: u32 = 4;
    let glyph = |x: f32, y: f32| {
        let dy = (y - 16.0).abs();
        let body = (8.0..12.0).contains(&x) && dy < 3.5;
        let cone = (11.0..17.0).contains(&x) && dy < 3.5 + (x - 11.0) * 0.75;
        let r = ((x - 16.0).powi(2) + (y - 16.0).powi(2)).sqrt();
        let wave = x > 18.0
            && dy < (x - 16.0) * 0.9
            && ((3.8..5.6).contains(&r) || (7.6..9.4).contains(&r));
        body || cone || wave
    };
    let tile = |x: f32, y: f32| {
        let (dx, dy) = ((x - 16.0).abs() - 8.0, (y - 16.0).abs() - 8.0);
        dx.max(0.0).hypot(dy.max(0.0)) < 7.5
    };
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for py in 0..SIZE {
        for px in 0..SIZE {
            let (mut covered, mut white) = (0, 0);
            for i in 0..SAMPLES * SAMPLES {
                let x = px as f32 + ((i % SAMPLES) as f32 + 0.5) / SAMPLES as f32;
                let y = py as f32 + ((i / SAMPLES) as f32 + 0.5) / SAMPLES as f32;
                covered += tile(x, y) as u32;
                white += glyph(x, y) as u32;
            }
            let mix = white as f32 / covered.max(1) as f32;
            for shift in [16, 8, 0] {
                let c = (color >> shift & 0xff) as f32;
                rgba.push((c + (255.0 - c) * mix.min(1.0)) as u8);
            }
            rgba.push((covered * 255 / (SAMPLES * SAMPLES)) as u8);
        }
    }
    Ok(Icon::from_rgba(rgba, SIZE, SIZE)?)
}
