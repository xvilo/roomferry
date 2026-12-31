use std::path::PathBuf;

use roomferry_sonos::{ClientConfig, Tokens};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Player whose group receives the audio.
    pub room: Option<String>,
    /// Audio device to capture.
    pub source: Option<String>,
    /// Silence this computer while streaming, when capturing a real output.
    pub mute_here: bool,
    /// Player addresses to use instead of discovery, for networks that block multicast.
    pub players: Vec<String>,
    /// Silence sent before the audio. Raise it if playback stutters; it adds delay.
    pub buffer_ms: u64,
    /// Look for new versions and install them while nothing is streaming.
    pub auto_update: bool,
    /// Version last installed without asking, so a failing update isn't repeated forever.
    pub update_tried: Option<String>,
    pub sonos: ClientConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            room: None,
            source: None,
            mute_here: true,
            players: Vec::new(),
            buffer_ms: 300,
            auto_update: true,
            update_tried: None,
            sonos: ClientConfig::default(),
        }
    }
}

pub fn path() -> PathBuf {
    std::env::var_os("ROOMFERRY_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::config_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("roomferry")
                .join("config.json")
        })
}

impl Config {
    /// `Err` when a file exists but can't be read, so it is never overwritten.
    pub fn load() -> anyhow::Result<Self> {
        let mut config: Self = match std::fs::read(path()) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e.into()),
        };
        if let Ok(players) = std::env::var("ROOMFERRY_PLAYERS") {
            config.players = players.split(',').map(|p| p.trim().to_owned()).collect();
        }
        Ok(config)
    }

    /// Change one setting in the file, keeping edits the user made meanwhile.
    pub fn update(change: impl FnOnce(&mut Self)) {
        let result = (|| -> anyhow::Result<()> {
            let path = path();
            let mut config: Self = match std::fs::read(&path) {
                Ok(bytes) => serde_json::from_slice(&bytes)?,
                Err(_) => Self::default(),
            };
            change(&mut config);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let temporary = path.with_extension("tmp");
            std::fs::write(&temporary, serde_json::to_vec_pretty(&config)?)?;
            std::fs::rename(temporary, path)?;
            Ok(())
        })();
        if let Err(e) = result {
            log::warn!("could not save settings: {e}");
        }
    }
}

/// The refresh token, kept in the OS credential store.
pub mod secrets {
    use super::Tokens;

    fn entry() -> keyring::Result<keyring::Entry> {
        keyring::Entry::new("RoomFerry", "sonos-refresh-token")
    }

    pub fn load() -> Option<Tokens> {
        let refresh_token = entry().and_then(|e| e.get_password()).ok()?;
        // An expired access token makes the first request fetch a new one.
        Some(Tokens {
            access_token: String::new(),
            refresh_token,
            expires_at: 0,
        })
    }

    pub fn store(tokens: &Tokens) {
        if let Err(e) = entry().and_then(|e| e.set_password(&tokens.refresh_token)) {
            log::warn!("could not store the Sonos login: {e}");
        }
    }

    pub fn clear() {
        let _ = entry().and_then(|e| e.delete_credential());
    }
}
