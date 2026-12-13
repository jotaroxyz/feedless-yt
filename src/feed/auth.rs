use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rand::{distributions::Alphanumeric, Rng};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use url::Url;

const SCOPE: &str = "https://www.googleapis.com/auth/youtube.readonly";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct OAuthClient {
    pub(crate) client_id: String,
    pub(crate) client_secret: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Credentials {
    pub(crate) client: OAuthClient,
    pub(crate) refresh_token: String,
}

#[derive(Clone, Debug)]
pub(crate) struct Session {
    pub(crate) refresh_token: String,
    access_token: Arc<Mutex<Option<(String, Instant)>>>,
}

impl Session {
    pub(crate) fn new(refresh_token: String) -> Self {
        Self {
            refresh_token,
            access_token: Arc::new(Mutex::new(None)),
        }
    }
}

pub(crate) fn login_flow(client_config: &OAuthClient) -> Result<(Session, String)> {
    let listener =
        TcpListener::bind("127.0.0.1:0").context("could not open a local OAuth callback")?;
    let port = listener.local_addr()?.port();
    let state: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect();
    let verifier: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(64)
        .map(char::from)
        .collect();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let redirect_uri = format!("http://127.0.0.1:{port}/oauth2callback");
    let mut auth = Url::parse("https://accounts.google.com/o/oauth2/v2/auth")?;
    auth.query_pairs_mut()
        .append_pair("client_id", &client_config.client_id)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", SCOPE)
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent")
        .append_pair("state", &state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    webbrowser::open(auth.as_str()).context("could not open the system browser")?;
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + Duration::from_secs(180);
    let callback = loop {
        if Instant::now() >= deadline {
            return Err(anyhow!("Google sign-in timed out"));
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_read_timeout(Some(Duration::from_secs(5)))?;
                let request = match read_callback(&mut stream) {
                    Ok(request) => request,
                    Err(_) => continue,
                };
                let parsed = match parse_callback(&request) {
                    Ok(callback) => callback,
                    Err(_) => {
                        let _ = stream
                            .write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");
                        continue;
                    }
                };
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\nYou can return to Feedless.",
                );
                break parsed;
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(error.into()),
        }
    };
    if callback.state.as_deref() != Some(state.as_str()) {
        return Err(anyhow!("Google sign-in state did not match"));
    }
    let code = callback.code.ok_or_else(|| {
        anyhow!(callback
            .error
            .unwrap_or_else(|| "Google sign-in was cancelled".into()))
    })?;
    let token = crate::platform::net::http_client(crate::platform::net::HttpPreset::OAuthToken)?
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("client_id", client_config.client_id.as_str()),
            ("client_secret", client_config.client_secret.as_str()),
            ("code", code.as_str()),
            ("code_verifier", verifier.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("grant_type", "authorization_code"),
        ])
        .send()?
        .error_for_status()?
        .json::<TokenResponse>()?;
    let access_token = token.access_token;
    let session = Session::new(token.refresh_token.unwrap_or_default());
    *session
        .access_token
        .lock()
        .map_err(|_| anyhow!("OAuth token cache is unavailable"))? = Some((
        access_token.clone(),
        Instant::now() + Duration::from_secs(token.expires_in.unwrap_or(3600)),
    ));
    Ok((session, access_token))
}

fn read_callback(stream: &mut TcpStream) -> Result<String> {
    let mut bytes = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 1024];
    while bytes.len() < 8192 {
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..read]);
        if bytes.windows(4).any(|window| window == b"\r\n\r\n")
            || bytes.windows(2).any(|window| window == b"\n\n")
        {
            break;
        }
    }
    if bytes.len() >= 8192 {
        return Err(anyhow!("OAuth callback request was too large"));
    }
    let request = String::from_utf8(bytes).context("OAuth callback was not UTF-8")?;
    request
        .lines()
        .next()
        .ok_or_else(|| anyhow!("OAuth callback was empty"))
        .map(str::to_owned)
}

struct Callback {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
}

fn parse_callback(request: &str) -> Result<Callback> {
    let mut parts = request.split_whitespace();
    if parts.next() != Some("GET") {
        return Err(anyhow!("OAuth callback method was not GET"));
    }
    let path = parts
        .next()
        .ok_or_else(|| anyhow!("OAuth callback request was malformed"))?;
    let url = Url::parse(&format!("http://localhost{path}"))?;
    if url.path() != "/oauth2callback" {
        return Err(anyhow!("unexpected OAuth callback path"));
    }
    let mut params = HashMap::new();
    for (key, value) in url.query_pairs() {
        if !matches!(key.as_ref(), "state" | "code" | "error") {
            continue;
        }
        if params
            .insert(key.into_owned(), value.into_owned())
            .is_some()
        {
            return Err(anyhow!("OAuth callback contains duplicate parameters"));
        }
    }
    Ok(Callback {
        state: params.remove("state"),
        code: params.remove("code"),
        error: params.remove("error"),
    })
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: Option<u64>,
    refresh_token: Option<String>,
}

fn refresh_access_token(
    client: &Client,
    client_config: &OAuthClient,
    refresh_token: &str,
) -> Result<TokenResponse> {
    let token = client
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("client_id", client_config.client_id.as_str()),
            ("client_secret", client_config.client_secret.as_str()),
            ("refresh_token", refresh_token),
            ("grant_type", "refresh_token"),
        ])
        .send()?
        .error_for_status()?
        .json::<TokenResponse>()?;
    Ok(token)
}

pub(crate) fn session_access(
    client: &Client,
    client_config: &OAuthClient,
    session: &Session,
) -> Result<String> {
    let mut cached = session
        .access_token
        .lock()
        .map_err(|_| anyhow!("OAuth token cache is unavailable"))?;
    if let Some((token, expires_at)) = cached.as_ref() {
        if expires_at.saturating_duration_since(Instant::now()) > Duration::from_secs(60) {
            return Ok(token.clone());
        }
    }
    let token = refresh_access_token(client, client_config, &session.refresh_token)?;
    let expires_at = Instant::now() + Duration::from_secs(token.expires_in.unwrap_or(3600));
    let access_token = token.access_token;
    *cached = Some((access_token.clone(), expires_at));
    Ok(access_token)
}

pub(crate) fn revoke_token(token: &str) -> Result<()> {
    crate::platform::net::http_client(crate::platform::net::HttpPreset::OAuthRevoke)?
        .post("https://oauth2.googleapis.com/revoke")
        .form(&[("token", token)])
        .send()?
        .error_for_status()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{parse_callback, session_access, OAuthClient, Session};
    use reqwest::blocking::Client;
    use std::{time::Duration, time::Instant};

    #[test]
    fn oauth_access_token_is_reused_until_near_expiry() {
        let session = Session::new("refresh".into());
        *session.access_token.lock().unwrap() = Some((
            "cached-access".into(),
            Instant::now() + Duration::from_secs(600),
        ));
        let client = Client::builder().build().unwrap();
        let config = OAuthClient {
            client_id: "unused-client".into(),
            client_secret: "unused-secret".into(),
        };
        assert_eq!(
            session_access(&client, &config, &session).unwrap(),
            "cached-access"
        );
    }

    #[test]
    fn callback_requires_the_expected_path() {
        let callback = parse_callback("GET /oauth2callback?state=abc&code=xyz HTTP/1.1")
            .expect("valid callback");
        assert_eq!(callback.state.as_deref(), Some("abc"));
        assert_eq!(callback.code.as_deref(), Some("xyz"));
        assert!(parse_callback("GET /favicon.ico HTTP/1.1").is_err());
    }
}
