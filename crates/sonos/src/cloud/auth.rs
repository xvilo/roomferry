//! Signing in to a Sonos account in the browser, and the tokens that gives.

use std::time::{SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::STANDARD, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Error, Result};

const AUTHORIZE: &str = "https://api.sonos.com/login/v3/oauth";
pub(super) const TOKEN: &str = "https://api.sonos.com/login/v3/oauth/access";
const SERVICE: &str = "https://roomferry.com";

/// How to sign in: through the RoomFerry service, which holds the project's Sonos
/// credentials, or directly at Sonos when all three fields of an own Control API
/// integration from <https://developer.sonos.com> are filled in.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ClientConfig {
    pub client_id: String,
    pub client_secret: String,
    /// Sonos only accepts public HTTPS addresses. See docs/sonos-login.md.
    pub redirect_uri: String,
    /// Address of the service, when it is not <https://roomferry.com>.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
}

impl ClientConfig {
    pub fn has_own_credentials(&self) -> bool {
        ![&self.client_id, &self.client_secret, &self.redirect_uri]
            .iter()
            .any(|s| s.trim().is_empty())
    }

    pub(super) fn service_url(&self, endpoint: &str) -> String {
        let service = self.service.as_deref().unwrap_or(SERVICE);
        format!("{}/sonos/{endpoint}", service.trim_end_matches('/'))
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    /// Unix seconds.
    pub expires_at: u64,
}

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(super) fn encode(s: &str) -> String {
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
    /// Sent to Sonos with own credentials. The service makes its own.
    state: String,
    /// Proves to the service that the code it gets comes from the app that started
    /// this sign-in. Only its hash leaves the app before that.
    verifier: String,
}

fn random(bytes: &mut [u8]) -> Result<String> {
    getrandom::fill(bytes).map_err(|e| Error::Invalid(e.to_string()))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

impl PendingLogin {
    pub fn new(config: ClientConfig) -> Result<Self> {
        Ok(Self {
            config,
            state: random(&mut [0; 24])?,
            verifier: random(&mut [0; 32])?,
        })
    }

    pub fn authorize_url(&self) -> String {
        if !self.config.has_own_credentials() {
            let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&self.verifier));
            return format!("{}?challenge={challenge}", self.config.service_url("login"));
        }
        format!(
            "{AUTHORIZE}?client_id={}&response_type=code&state={}&scope=playback-control-all&redirect_uri={}",
            encode(&self.config.client_id),
            encode(&self.state),
            encode(&self.config.redirect_uri),
        )
    }

    /// Finish with the address the browser ended up on (or just its query string).
    pub fn finish(&self, redirected: &str) -> Result<Tokens> {
        let (code, state) = self.code_from(redirected)?;
        if !self.config.has_own_credentials() {
            return request_tokens_from_service(
                &self.config.service_url("token"),
                &json!({ "code": code, "state": state, "verifier": self.verifier }),
                None,
            );
        }
        request_tokens(
            &self.config,
            TOKEN,
            &format!(
                "grant_type=authorization_code&code={}&redirect_uri={}",
                encode(&code),
                encode(&self.config.redirect_uri)
            ),
            None,
        )
    }

    /// The code and the state in that address.
    fn code_from(&self, redirected: &str) -> Result<(String, String)> {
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
        // Guards against a code from someone else's login being injected. The service
        // checks its own state, and the verifier with it.
        let state = get("state")
            .filter(|state| !self.config.has_own_credentials() || *state == self.state)
            .ok_or_else(|| Error::Invalid("that address is not from this sign-in".into()))?;
        let code =
            get("code").ok_or_else(|| Error::Invalid("that address has no sign-in code".into()))?;
        Ok((code, state))
    }
}

/// Asks Sonos at `url` for tokens, with own credentials.
pub(super) fn request_tokens(
    config: &ClientConfig,
    url: &str,
    body: &str,
    old_refresh: Option<&str>,
) -> Result<Tokens> {
    let basic = STANDARD.encode(format!("{}:{}", config.client_id, config.client_secret));
    let response = crate::agent(15_000)
        .post(url)
        .header(
            "Content-Type",
            "application/x-www-form-urlencoded;charset=utf-8",
        )
        .header("Authorization", format!("Basic {basic}"))
        .send(body)?;
    read_tokens(response, old_refresh)
}

/// Asks the RoomFerry service at `url` for tokens.
pub(super) fn request_tokens_from_service(
    url: &str,
    body: &Value,
    old_refresh: Option<&str>,
) -> Result<Tokens> {
    read_tokens(crate::agent(15_000).post(url).send_json(body)?, old_refresh)
}

/// A renewal may come without a refresh token; `old_refresh` is then kept.
fn read_tokens(
    mut response: ureq::http::Response<ureq::Body>,
    old_refresh: Option<&str>,
) -> Result<Tokens> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn pending() -> PendingLogin {
        PendingLogin::new(ClientConfig {
            client_id: "id".into(),
            client_secret: "s".into(),
            redirect_uri: "https://example.com/cb?x=1".into(),
            service: None,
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
        assert_eq!(login.code_from(&good).unwrap().0, "a/b");
        assert!(
            login
                .code_from("https://example.com/cb?state=nope&code=x")
                .is_err()
        );
        assert!(login.code_from("https://example.com/cb?code=x").is_err());
    }
}
