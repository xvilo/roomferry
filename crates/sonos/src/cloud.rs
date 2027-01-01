use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::STANDARD, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Backend, Error, Group, PlayState, Player, Result};

const AUTHORIZE: &str = "https://api.sonos.com/login/v3/oauth";
const TOKEN: &str = "https://api.sonos.com/login/v3/oauth/access";
const API: &str = "https://api.ws.sonos.com/control/api/v1";
const APP_ID: &str = "app.roomferry.desktop";

/// Credentials of a Control API integration from <https://developer.sonos.com>.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ClientConfig {
    pub client_id: String,
    pub client_secret: String,
    /// Sonos only accepts public HTTPS addresses. See docs/sonos-login.md.
    pub redirect_uri: String,
}

impl ClientConfig {
    pub fn is_complete(&self) -> bool {
        ![&self.client_id, &self.client_secret, &self.redirect_uri]
            .iter()
            .any(|s| s.trim().is_empty())
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    /// Unix seconds.
    pub expires_at: u64,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 2;
            }
            (b'+', _) => out.push(b' '),
            (b, _) => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A browser login in progress.
pub struct PendingLogin {
    config: ClientConfig,
    state: String,
}

impl PendingLogin {
    pub fn new(config: ClientConfig) -> Result<Self> {
        if !config.is_complete() {
            return Err(Error::Invalid(
                "Sonos developer credentials are not set up".into(),
            ));
        }
        let mut random = [0u8; 24];
        getrandom::fill(&mut random).map_err(|e| Error::Invalid(e.to_string()))?;
        Ok(Self {
            config,
            state: URL_SAFE_NO_PAD.encode(random),
        })
    }

    pub fn authorize_url(&self) -> String {
        format!(
            "{AUTHORIZE}?client_id={}&response_type=code&state={}&scope=playback-control-all&redirect_uri={}",
            encode(&self.config.client_id),
            encode(&self.state),
            encode(&self.config.redirect_uri),
        )
    }

    /// Finish with the address the browser ended up on (or just its query string).
    pub fn finish(&self, redirected: &str) -> Result<Tokens> {
        let code = self.code_from(redirected)?;
        request_tokens(
            &self.config,
            &format!(
                "grant_type=authorization_code&code={}&redirect_uri={}",
                encode(&code),
                encode(&self.config.redirect_uri)
            ),
            None,
        )
    }

    fn code_from(&self, redirected: &str) -> Result<String> {
        let query = redirected.trim();
        let query = query.split_once('?').map_or(query, |(_, q)| q);
        let query = query.split('#').next().unwrap_or("");
        let get = |name: &str| {
            query.split('&').find_map(|pair| {
                let (k, v) = pair.split_once('=')?;
                (k == name).then(|| decode(v))
            })
        };
        if let Some(error) = get("error") {
            return Err(Error::Invalid(format!(
                "Sonos declined the sign-in: {error}"
            )));
        }
        // Guards against a code from someone else's login being injected.
        if get("state").as_deref() != Some(&self.state) {
            return Err(Error::Invalid(
                "that address is not from this sign-in".into(),
            ));
        }
        get("code").ok_or_else(|| Error::Invalid("that address has no sign-in code".into()))
    }
}

fn request_tokens(config: &ClientConfig, body: &str, old_refresh: Option<&str>) -> Result<Tokens> {
    let basic = STANDARD.encode(format!("{}:{}", config.client_id, config.client_secret));
    let mut response = crate::agent(15_000)
        .post(TOKEN)
        .header(
            "Content-Type",
            "application/x-www-form-urlencoded;charset=utf-8",
        )
        .header("Authorization", format!("Basic {basic}"))
        .send(body)?;
    let status = response.status().as_u16();
    match status {
        200 => {}
        400 | 401 | 403 => return Err(Error::LoginRequired),
        _ => {
            return Err(Error::Protocol(format!(
                "sign-in failed with HTTP {status}"
            )));
        }
    }
    let reply: Value = response.body_mut().read_json()?;
    let text = |k: &str| reply[k].as_str().map(str::to_owned);
    Ok(Tokens {
        access_token: text("access_token")
            .ok_or_else(|| Error::Protocol("no access token".into()))?,
        refresh_token: text("refresh_token")
            .or_else(|| old_refresh.map(Into::into))
            .ok_or_else(|| Error::Protocol("no refresh token".into()))?,
        expires_at: now() + reply["expires_in"].as_u64().unwrap_or(3600),
    })
}

/// The official Control API. Commands go through Sonos' servers, but players still
/// fetch the audio stream directly from this computer.
pub struct CloudBackend {
    agent: ureq::Agent,
    config: ClientConfig,
    tokens: Tokens,
    on_refresh: Box<dyn Fn(&Tokens) + Send>,
}

impl CloudBackend {
    /// `on_refresh` is called with new tokens so they can be stored.
    pub fn new(
        config: ClientConfig,
        tokens: Tokens,
        on_refresh: impl Fn(&Tokens) + Send + 'static,
    ) -> Self {
        Self {
            agent: crate::agent(10_000),
            config,
            tokens,
            on_refresh: Box::new(on_refresh),
        }
    }

    fn refresh(&mut self) -> Result<()> {
        let body = format!(
            "grant_type=refresh_token&refresh_token={}",
            encode(&self.tokens.refresh_token)
        );
        self.tokens = request_tokens(&self.config, &body, Some(&self.tokens.refresh_token))?;
        (self.on_refresh)(&self.tokens);
        Ok(())
    }

    fn api(&mut self, path: &str, body: Option<Value>) -> Result<Value> {
        if self.tokens.expires_at < now() + 60 {
            self.refresh()?;
        }
        let mut refreshed = false;
        loop {
            let url = format!("{API}{path}");
            let auth = format!("Bearer {}", self.tokens.access_token);
            let mut response = match &body {
                Some(body) => self
                    .agent
                    .post(url)
                    .header("Authorization", auth)
                    .send_json(body)?,
                None => self.agent.get(url).header("Authorization", auth).call()?,
            };
            let status = response.status().as_u16();
            if status == 401 && !refreshed {
                refreshed = true;
                self.refresh()?;
                continue;
            }
            let reply: Value = response.body_mut().read_json().unwrap_or(Value::Null);
            return match status {
                200..=299 => Ok(reply),
                401 | 403 => Err(Error::LoginRequired),
                _ => Err(Error::Protocol(
                    reply["errorCode"]
                        .as_str()
                        .map_or(format!("HTTP {status}"), Into::into),
                )),
            };
        }
    }

    fn modify(&mut self, group: &Group, add: &[&str], remove: &[&str]) -> Result<()> {
        self.api(
            &format!("/groups/{}/groups/modifyGroupMembers", encode(&group.id)),
            Some(json!({ "playerIdsToAdd": add, "playerIdsToRemove": remove })),
        )?;
        Ok(())
    }
}

fn parse_groups(reply: &Value, household: &str) -> Vec<Group> {
    let str_of = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let players: Vec<Player> = reply["players"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| Player {
            id: str_of(&p["id"]),
            name: str_of(&p["name"]),
            ip: p["websocketUrl"]
                .as_str()
                .and_then(|u| u.strip_prefix("wss://")?.split([':', '/']).next())
                .map(Into::into),
            household: household.into(),
            volume: None,
        })
        .collect();
    reply["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|g| {
            let ids: Vec<_> = g["playerIds"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let mut group = Group {
                id: str_of(&g["id"]),
                coordinator: str_of(&g["coordinatorId"]),
                members: players
                    .iter()
                    .filter(|p| ids.contains(&p.id.as_str()))
                    .cloned()
                    .collect(),
                volume: None,
                muted: false,
                state: match g["playbackState"].as_str() {
                    Some("PLAYBACK_STATE_PLAYING" | "PLAYBACK_STATE_BUFFERING") => {
                        PlayState::Playing
                    }
                    _ => PlayState::Idle,
                },
            };
            group.sort_members();
            group
        })
        .filter(|g| !g.members.is_empty())
        .collect()
}

impl Backend for CloudBackend {
    fn groups(&mut self) -> Result<Vec<Group>> {
        let households = self.api("/households", None)?;
        let mut groups = Vec::new();
        for household in households["households"].as_array().into_iter().flatten() {
            let id = household["id"].as_str().unwrap_or_default();
            let reply = self.api(&format!("/households/{}/groups", encode(id)), None)?;
            groups.extend(parse_groups(&reply, id));
        }
        if groups.is_empty() {
            return Err(Error::NoPlayers);
        }
        for group in &mut groups {
            let path = format!("/groups/{}/groupVolume", encode(&group.id));
            if let Ok(volume) = self.api(&path, None) {
                group.volume = volume["volume"].as_u64().map(|v| v.min(100) as u8);
                group.muted = volume["muted"].as_bool().unwrap_or(false);
            }
            if group.members.len() > 1 {
                for player in &mut group.members {
                    let path = format!("/players/{}/playerVolume", encode(&player.id));
                    player.volume = self
                        .api(&path, None)
                        .ok()
                        .and_then(|v| Some(v["volume"].as_u64()?.min(100) as u8));
                }
            }
        }
        groups.sort_by_key(|g| g.name().to_lowercase());
        Ok(groups)
    }

    fn join(&mut self, player: &Player, _from: &Group, group: &Group) -> Result<()> {
        self.modify(group, &[&player.id], &[])
    }

    fn leave(&mut self, player: &Player, group: &Group) -> Result<()> {
        self.modify(group, &[], &[&player.id])
    }

    fn set_volume(&mut self, group: &Group, volume: u8) -> Result<()> {
        let path = format!("/groups/{}/groupVolume", encode(&group.id));
        self.api(&path, Some(json!({ "volume": volume.min(100) })))?;
        Ok(())
    }

    fn set_player_volume(&mut self, player: &Player, volume: u8) -> Result<()> {
        let path = format!("/players/{}/playerVolume", encode(&player.id));
        self.api(&path, Some(json!({ "volume": volume.min(100) })))?;
        Ok(())
    }

    fn set_muted(&mut self, group: &Group, muted: bool) -> Result<()> {
        let path = format!("/groups/{}/groupVolume/mute", encode(&group.id));
        self.api(&path, Some(json!({ "muted": muted })))?;
        Ok(())
    }

    fn play_stream(&mut self, group: &Group, url: &str, title: &str) -> Result<()> {
        let session = self.api(
            &format!("/groups/{}/playbackSession", encode(&group.id)),
            Some(json!({ "appId": APP_ID, "appContext": "desktop" })),
        )?;
        let session = session["sessionId"]
            .as_str()
            .ok_or_else(|| Error::Protocol("no playback session".into()))?;
        self.api(
            &format!(
                "/playbackSessions/{}/playbackSession/loadStreamUrl",
                encode(session)
            ),
            Some(json!({
                "streamUrl": url,
                "playOnCompletion": true,
                "stationMetadata": { "name": title },
            })),
        )?;
        Ok(())
    }

    fn stop_stream(&mut self, group: &Group, _url: &str) -> Result<()> {
        let path = format!("/groups/{}/playback/pause", encode(&group.id));
        self.api(&path, Some(json!({})))?;
        Ok(())
    }

    fn is_current(&mut self, _group: &Group, _url: &str) -> Result<Option<bool>> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending() -> PendingLogin {
        PendingLogin::new(ClientConfig {
            client_id: "id".into(),
            client_secret: "s".into(),
            redirect_uri: "https://example.com/cb?x=1".into(),
        })
        .unwrap()
    }

    #[test]
    fn redirect_uri_is_encoded() {
        let url = pending().authorize_url();
        assert!(url.ends_with("redirect_uri=https%3A%2F%2Fexample.com%2Fcb%3Fx%3D1"));
    }

    #[test]
    fn accepts_only_matching_state() {
        let login = pending();
        let good = format!("https://example.com/cb?state={}&code=a%2Fb", login.state);
        assert_eq!(login.code_from(&good).unwrap(), "a/b");
        assert!(
            login
                .code_from("https://example.com/cb?state=nope&code=x")
                .is_err()
        );
        assert!(login.code_from("https://example.com/cb?code=x").is_err());
    }

    #[test]
    fn reads_groups() {
        let reply = json!({
            "players": [
                {"id": "A", "name": "Attic", "websocketUrl": "wss://10.0.0.7:1443/websocket/api"},
                {"id": "B", "name": "Bath"}],
            "groups": [{"id": "B:1", "coordinatorId": "B", "playerIds": ["A", "B"],
                        "playbackState": "PLAYBACK_STATE_PLAYING"}]
        });
        let groups = parse_groups(&reply, "hh");
        assert_eq!(groups[0].name(), "Bath + Attic");
        assert_eq!(groups[0].members[1].ip.as_deref(), Some("10.0.0.7"));
        assert_eq!(groups[0].state, PlayState::Playing);
    }
}
