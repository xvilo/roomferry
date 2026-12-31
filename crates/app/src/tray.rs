use std::sync::Arc;

use gpui::App;
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

use crate::engine::{Connection, Snapshot, Streaming};

#[derive(Clone, Copy, Debug)]
pub enum TrayAction {
    Toggle,
    Open,
    Quit,
}

pub struct Tray {
    icon: TrayIcon,
    shown: Option<(u32, String)>,
}

impl Tray {
    /// Must run on the main thread after the app has launched.
    pub fn new(_cx: &App, actions: async_channel::Sender<TrayAction>) -> anyhow::Result<Self> {
        let menu = Menu::new();
        let open = MenuItem::new("Open RoomFerry", true, None);
        let quit = MenuItem::new("Quit", true, None);
        menu.append_items(&[&open, &quit])?;
        let quit_id = quit.id().clone();
        let from_menu = actions.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let quit = event.id == quit_id;
            let _ = from_menu.try_send(if quit {
                TrayAction::Quit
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
        Ok(Self { icon, shown: None })
    }

    pub fn update(&mut self, state: &Snapshot) {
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
