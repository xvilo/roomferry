//! The official Control API, which needs a Sonos account. auth.rs signs in.

mod auth;

use serde_json::{Value, json};

pub use self::auth::{ClientConfig, PendingLogin, Tokens};
use self::auth::{encode, now, request_tokens, request_tokens_from_service};
use crate::{Backend, Error, Group, PlayState, Player, Result};

const API: &str = "https://api.ws.sonos.com/control/api/v1";
const APP_ID: &str = "app.roomferry.desktop";

/// The official Control API. Commands go through Sonos' servers, but players still
/// fetch the audio stream directly from this computer.
pub struct CloudBackend {
    agent: ureq::Agent,
    config: ClientConfig,
    tokens: Tokens,
    on_refresh: Box<dyn Fn(&Tokens) + Send>,
    /// Addresses of the Control API and, with own credentials, of Sonos' token server.
    api: String,
    token: String,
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
            api: API.into(),
            token: auth::TOKEN.into(),
        }
    }

    fn refresh(&mut self) -> Result<()> {
        let old = &self.tokens.refresh_token;
        self.tokens = if self.config.has_own_credentials() {
            let body = format!("grant_type=refresh_token&refresh_token={}", encode(old));
            request_tokens(&self.config, &self.token, &body, Some(old))?
        } else {
            request_tokens_from_service(
                &self.config.service_url("refresh"),
                &json!({ "refresh_token": old }),
                Some(old),
            )?
        };
        (self.on_refresh)(&self.tokens);
        Ok(())
    }

    fn api(&mut self, path: &str, body: Option<Value>) -> Result<Value> {
        if self.tokens.expires_at < now() + 60 {
            self.refresh()?;
        }
        let mut refreshed = false;
        loop {
            let url = format!("{}{path}", self.api);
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
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
    };

    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use sha2::{Digest, Sha256};

    use super::*;

    /// Basic authorization for the id and secret of `FakeSonos::own_credentials`.
    const OWN_CREDENTIALS: &str = "Basic aWQ6c2VjcmV0";

    /// A stand-in for Sonos' servers and for the RoomFerry service. It knows one
    /// household with the rooms A and B in one group, and accepts the access token
    /// "fresh". The service's `state` is the challenge itself.
    struct FakeSonos {
        address: String,
        /// Every request as `METHOD path body`, the body without spaces.
        requests: Arc<Mutex<Vec<String>>>,
    }

    impl FakeSonos {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = format!("http://{}", listener.local_addr().unwrap());
            let requests = Arc::new(Mutex::new(Vec::new()));
            let seen = requests.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let _ = Self::serve(stream, &seen);
                }
            });
            Self { address, requests }
        }

        fn serve(stream: std::net::TcpStream, seen: &Mutex<Vec<String>>) -> Option<()> {
            let mut reader = BufReader::new(stream);
            let mut first = String::new();
            reader.read_line(&mut first).ok()?;
            let mut parts = first.split(' ');
            let (method, path) = (parts.next()?, parts.next()?);
            let (mut length, mut authorization) = (0, String::new());
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).ok()?;
                let lower = line.to_lowercase();
                if let Some(value) = lower.strip_prefix("content-length:") {
                    length = value.trim().parse().ok()?;
                } else if lower.starts_with("authorization:") {
                    authorization = line[14..].trim().to_owned();
                } else if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).ok()?;
            let body = String::from_utf8(body).ok()?;
            let sent: String = body.split_whitespace().collect();
            seen.lock().unwrap().push(format!("{method} {path} {sent}"));

            let (status, reply) = Self::answer(path, &authorization, &body);
            let reply = reply.to_string();
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                reply.len()
            );
            reader.get_mut().write_all((head + &reply).as_bytes()).ok()
        }

        fn answer(path: &str, authorization: &str, body: &str) -> (u16, Value) {
            if path == "/token" {
                return if authorization == OWN_CREDENTIALS && body.contains("refresh_token=good") {
                    (200, json!({"access_token": "fresh", "expires_in": 3600}))
                } else {
                    (400, json!({"error": "invalid_grant"}))
                };
            }
            if path.starts_with("/sonos/") {
                let sent: Value = serde_json::from_str(body).unwrap_or_default();
                let challenge = sent["verifier"]
                    .as_str()
                    .map(|v| URL_SAFE_NO_PAD.encode(Sha256::digest(v)));
                let tokens =
                    json!({"access_token": "fresh", "refresh_token": "next", "expires_in": 3600});
                return match path {
                    "/sonos/token" if sent["state"].as_str() != challenge.as_deref() => {
                        (400, json!({"error": "invalid_request"}))
                    }
                    "/sonos/token" if sent["code"] == "granted" => (200, tokens),
                    "/sonos/refresh" if sent["refresh_token"] == "good" => (200, tokens),
                    _ => (401, json!({"error": "invalid_grant"})),
                };
            }
            if authorization != "Bearer fresh" {
                return (401, Value::Null);
            }
            let reply = match path {
                "/households" => json!({"households": [{"id": "home"}]}),
                "/households/home/groups" => json!({
                    "players": [{"id": "A", "name": "Attic"}, {"id": "B", "name": "Bath"}],
                    "groups": [{"id": "A:1", "coordinatorId": "A", "playerIds": ["A", "B"]}],
                }),
                "/groups/A%3A1/groupVolume" => json!({"volume": 30, "muted": true}),
                "/players/A/playerVolume" => json!({"volume": 20}),
                "/players/B/playerVolume" => json!({"volume": 40}),
                _ => return (404, json!({"errorCode": "ERROR_RESOURCE_GONE"})),
            };
            (200, reply)
        }

        fn service(&self) -> ClientConfig {
            ClientConfig {
                service: Some(self.address.clone()),
                ..ClientConfig::default()
            }
        }

        fn own_credentials() -> ClientConfig {
            ClientConfig {
                client_id: "id".into(),
                client_secret: "secret".into(),
                redirect_uri: "https://example.com/callback.html".into(),
                service: None,
            }
        }

        /// A backend that talks to this server instead of Sonos.
        fn backend(
            &self,
            config: ClientConfig,
            access: &str,
            refresh: &str,
        ) -> (CloudBackend, Arc<Mutex<Vec<String>>>) {
            let stored = Arc::new(Mutex::new(Vec::new()));
            let store = stored.clone();
            let tokens = Tokens {
                access_token: access.into(),
                refresh_token: refresh.into(),
                expires_at: now() + 3600,
            };
            let mut backend = CloudBackend::new(config, tokens, move |tokens| {
                store.lock().unwrap().push(tokens.access_token.clone());
            });
            backend.api = self.address.clone();
            backend.token = format!("{}/token", self.address);
            (backend, stored)
        }

        fn requests(&self) -> Vec<String> {
            self.requests.lock().unwrap().clone()
        }
    }

    #[test]
    fn reads_rooms_with_the_volume_of_the_group_and_of_each_room() {
        let sonos = FakeSonos::start();
        let (mut backend, _) = sonos.backend(FakeSonos::own_credentials(), "fresh", "good");
        let groups = backend.groups().unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name(), "Attic + Bath");
        assert_eq!((groups[0].volume, groups[0].muted), (Some(30), true));
        let volumes: Vec<_> = groups[0].members.iter().map(|p| p.volume).collect();
        assert_eq!(volumes, [Some(20), Some(40)]);
    }

    #[test]
    fn a_room_volume_goes_to_that_room() {
        let sonos = FakeSonos::start();
        let (mut backend, _) = sonos.backend(FakeSonos::own_credentials(), "fresh", "good");
        let groups = backend.groups().unwrap();
        backend
            .set_player_volume(&groups[0].members[1], 41)
            .unwrap();
        assert_eq!(
            sonos.requests().last().unwrap(),
            r#"POST /players/B/playerVolume {"volume":41}"#
        );
    }

    #[test]
    fn an_old_token_is_renewed_and_the_new_one_is_stored() {
        let sonos = FakeSonos::start();
        let (mut backend, stored) = sonos.backend(FakeSonos::own_credentials(), "old", "good");
        assert_eq!(backend.groups().unwrap().len(), 1);
        assert_eq!(*stored.lock().unwrap(), ["fresh"]);
        assert_eq!(backend.tokens.refresh_token, "good");
        assert!(sonos.requests()[1].starts_with("POST /token grant_type=refresh_token"));
    }

    #[test]
    fn a_login_that_sonos_no_longer_accepts_asks_to_sign_in_again() {
        let sonos = FakeSonos::start();
        let (mut backend, stored) = sonos.backend(FakeSonos::own_credentials(), "old", "revoked");
        assert!(matches!(backend.groups(), Err(Error::LoginRequired)));
        assert!(stored.lock().unwrap().is_empty());
    }

    #[test]
    fn the_service_renews_an_old_token() {
        let sonos = FakeSonos::start();
        let (mut backend, stored) = sonos.backend(sonos.service(), "old", "good");
        assert_eq!(backend.groups().unwrap().len(), 1);
        assert_eq!(*stored.lock().unwrap(), ["fresh"]);
        assert_eq!(backend.tokens.refresh_token, "next");
        assert_eq!(
            sonos.requests()[1],
            r#"POST /sonos/refresh {"refresh_token":"good"}"#
        );
    }

    #[test]
    fn a_login_that_the_service_no_longer_renews_asks_to_sign_in_again() {
        let sonos = FakeSonos::start();
        let (mut backend, stored) = sonos.backend(sonos.service(), "old", "revoked");
        assert!(matches!(backend.groups(), Err(Error::LoginRequired)));
        assert!(stored.lock().unwrap().is_empty());
    }

    /// The address the browser ends on after `login`, as the service would send it.
    fn redirected(login: &PendingLogin, service: &str) -> String {
        let url = login.authorize_url();
        let challenge = url
            .strip_prefix(&format!("{service}/sonos/login?challenge="))
            .expect("the sign-in opens at the service");
        format!("http://127.0.0.1:47811/callback?code=granted&state={challenge}")
    }

    #[test]
    fn signs_in_through_the_service() {
        let sonos = FakeSonos::start();
        let login = PendingLogin::new(sonos.service()).unwrap();
        let tokens = login.finish(&redirected(&login, &sonos.address)).unwrap();
        assert_eq!(tokens.access_token, "fresh");
        assert_eq!(tokens.refresh_token, "next");
    }

    #[test]
    fn a_code_from_another_sign_in_is_refused() {
        let sonos = FakeSonos::start();
        let login = PendingLogin::new(sonos.service()).unwrap();
        let other = PendingLogin::new(sonos.service()).unwrap();
        let address = redirected(&other, &sonos.address);
        assert!(matches!(login.finish(&address), Err(Error::LoginRequired)));
    }

    #[test]
    fn a_sign_in_that_sonos_declined_asks_nothing_of_the_service() {
        let sonos = FakeSonos::start();
        let login = PendingLogin::new(sonos.service()).unwrap();
        let declined = login.finish("http://127.0.0.1:47811/callback?error=access_denied");
        assert!(matches!(declined, Err(Error::Invalid(e)) if e.contains("access_denied")));
        assert!(sonos.requests().is_empty());
    }

    #[test]
    fn own_credentials_sign_in_at_sonos() {
        let login = PendingLogin::new(FakeSonos::own_credentials()).unwrap();
        assert!(login.authorize_url().starts_with("https://api.sonos.com/"));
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
