use std::path::{Path, PathBuf};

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
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let mut config = Self::read(path)?;
        if let Ok(players) = std::env::var("ROOMFERRY_PLAYERS") {
            config.players = players.split(',').map(|p| p.trim().to_owned()).collect();
        }
        if let Ok(service) = std::env::var("ROOMFERRY_SONOS_SERVICE") {
            config.sonos.service = Some(service);
        }
        Ok(config)
    }

    fn read(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Change one setting in the file, keeping edits the user made meanwhile.
    pub fn update(path: &Path, change: impl FnOnce(&mut Self)) {
        let result = (|| -> anyhow::Result<()> {
            let mut config = Self::read(path)?;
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
        // The engine tests and test copies load and clear the login, which must never
        // be the one of the person running them.
        if cfg!(test) || std::env::var_os("ROOMFERRY_NO_KEYCHAIN").is_some() {
            keyring::set_default_credential_builder(keyring::mock::default_credential_builder());
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn file(test: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("roomferry-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder.join("settings").join("config.json")
    }

    #[test]
    fn without_a_file_the_defaults_apply() {
        let config = Config::load(&file("none")).unwrap();
        assert!(config.mute_here && config.auto_update);
        assert_eq!(config.buffer_ms, 300);
    }

    #[test]
    fn a_file_from_before_the_sign_in_service_still_loads() {
        let path = file("old");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let old = r#"{"sonos": {"client_id": "", "client_secret": "", "redirect_uri": ""}}"#;
        std::fs::write(&path, old).unwrap();

        let config = Config::load(&path).unwrap();
        assert!(!config.sonos.has_own_credentials());
        assert_eq!(config.sonos.service, None);
    }

    #[test]
    fn a_change_keeps_what_the_user_wrote_in_the_file() {
        let path = file("change");
        Config::update(&path, |c| c.room = Some("kitchen".into()));
        let mut edited = Config::load(&path).unwrap();
        edited.buffer_ms = 900;
        std::fs::write(&path, serde_json::to_vec(&edited).unwrap()).unwrap();

        Config::update(&path, |c| c.mute_here = false);

        let config = Config::load(&path).unwrap();
        assert_eq!(config.room.as_deref(), Some("kitchen"));
        assert_eq!(config.buffer_ms, 900);
        assert!(!config.mute_here);
    }

    #[test]
    fn a_file_with_a_mistake_is_left_alone() {
        let path = file("broken");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let broken = r#"{"room": "kitchen", "buffer_ms": }"#;
        std::fs::write(&path, broken).unwrap();

        assert!(Config::load(&path).is_err());
        Config::update(&path, |c| c.mute_here = false);

        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
    }
}
