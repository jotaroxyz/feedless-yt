use super::FeedError;
use crate::platform::{logging, net};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rand::{distributions::Alphanumeric, Rng};
use reqwest::blocking::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use url::Url;

const SCOPE: &str = "https://www.googleapis.com/auth/youtube.readonly";

pub(crate) use crate::data::auth::{Credentials, OAuthClient};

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

#[derive(Debug)]
struct CallbackRejected;

pub(crate) struct PendingLogin {
    listener: TcpListener,
    state: String,
    verifier: String,
    redirect_uri: String,
}

pub(crate) fn begin_login(
    client_config: &OAuthClient,
) -> Result<(PendingLogin, String), FeedError> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|error| {
        logging::error(format!(
            "oauth listener failed stage=bind addr=127.0.0.1 {}",
            logging::io_error(&error)
        ));
        FeedError::OAuthListener
    })?;
    let port = listener
        .local_addr()
        .map_err(|error| {
            logging::error(format!(
                "oauth listener failed stage=address {}",
                logging::io_error(&error)
            ));
            FeedError::Io
        })?
        .port();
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
    let mut auth = Url::parse("https://accounts.google.com/o/oauth2/v2/auth").map_err(|error| {
        logging::error(format!("oauth auth url invalid error={error}"));
        FeedError::Url
    })?;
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
    Ok((
        PendingLogin {
            listener,
            state,
            verifier,
            redirect_uri,
        },
        auth.into(),
    ))
}

impl PendingLogin {
    pub(crate) fn wait(
        self,
        client_config: &OAuthClient,
        cancel: Option<&AtomicBool>,
    ) -> Result<(Session, String), FeedError> {
        let listener = self.listener;
        listener.set_nonblocking(true).map_err(|error| {
            logging::error(format!(
                "oauth listener failed stage=nonblocking {}",
                logging::io_error(&error)
            ));
            FeedError::Io
        })?;
        let deadline = Instant::now() + Duration::from_secs(180);
        let callback = loop {
            if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                return Err(FeedError::SignInCancelled);
            }
            if Instant::now() >= deadline {
                logging::debug("oauth sign-in timed out");
                return Err(FeedError::SignInTimeout);
            }
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .map_err(|error| {
                            logging::error(format!(
                                "oauth listener failed stage=read_timeout {}",
                                logging::io_error(&error)
                            ));
                            FeedError::Io
                        })?;
                    let Ok(request) = read_callback(&mut stream) else {
                        continue;
                    };
                    let Ok(callback) = parse_callback(&request) else {
                        if let Err(error) =
                            stream.write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n")
                        {
                            logging::debug(format!(
                                "oauth callback write failed status=404 {}",
                                logging::io_error(&error)
                            ));
                        }
                        continue;
                    };
                    if let Err(error) = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\nYou can return to Feedless.",
                    ) {
                        logging::debug(format!(
                            "oauth callback write failed status=200 {}",
                            logging::io_error(&error)
                        ));
                    }
                    break callback;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(50));
                }
                Err(error) => {
                    logging::error(format!(
                        "oauth listener failed stage=accept {}",
                        logging::io_error(&error)
                    ));
                    return Err(FeedError::Io);
                }
            }
        };
        if callback.state.as_deref() != Some(self.state.as_str()) {
            logging::warn("oauth callback rejected reason=state_mismatch");
            return Err(FeedError::SignInStateMismatch);
        }
        let Some(code) = callback.code else {
            let error = callback.error;
            match &error {
                Some(message) => logging::debug(format!(
                    "oauth callback rejected reason=provider_error error={}",
                    logging::sanitize_untrusted(message, 80)
                )),
                None => logging::debug("oauth callback rejected reason=missing_code"),
            }
            return Err(FeedError::SignInRejected { message: error });
        };
        let token = crate::platform::net::http_client(crate::platform::net::HttpPreset::OAuthToken)
            .map_err(|_| FeedError::Request)?
            .post("https://oauth2.googleapis.com/token")
            .form(&[
                ("client_id", client_config.client_id.as_str()),
                ("client_secret", client_config.client_secret.as_str()),
                ("code", code.as_str()),
                ("code_verifier", self.verifier.as_str()),
                ("redirect_uri", self.redirect_uri.as_str()),
                ("grant_type", "authorization_code"),
            ])
            .send()
            .map_err(|error| {
                logging::warn(format!(
                    "oauth token exchange failed stage=request {}",
                    net::error_detail(&error)
                ));
                FeedError::Request
            })?
            .error_for_status()
            .map_err(|error| {
                logging::warn(format!(
                    "oauth token exchange failed stage=status {}",
                    net::error_detail(&error)
                ));
                FeedError::Request
            })?
            .json::<TokenResponse>()
            .map_err(|error| {
                logging::warn(format!(
                    "oauth token exchange failed stage=parse {}",
                    net::error_detail(&error)
                ));
                FeedError::Request
            })?;
        let access_token = token.access_token;
        let session = Session::new(token.refresh_token.unwrap_or_default());
        *session.access_token.lock().map_err(|_| {
            logging::error("oauth token exchange failed stage=cache_lock");
            FeedError::TokenCache
        })? = Some((
            access_token.clone(),
            Instant::now() + Duration::from_secs(token.expires_in.unwrap_or(3600)),
        ));
        Ok((session, access_token))
    }
}

pub(crate) fn login_flow(client_config: &OAuthClient) -> Result<(Session, String), FeedError> {
    let (pending, url) = begin_login(client_config)?;
    webbrowser::open(&url).map_err(|error| {
        logging::error(format!(
            "oauth browser open failed error={}",
            logging::sanitize_untrusted(&error.to_string(), 120)
        ));
        FeedError::BrowserOpen
    })?;
    pending.wait(client_config, None)
}

fn read_callback(stream: &mut TcpStream) -> Result<String, CallbackRejected> {
    let mut bytes = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 1024];
    while bytes.len() < 8192 {
        let read = stream.read(&mut chunk).map_err(|_| CallbackRejected)?;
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
        return Err(CallbackRejected);
    }
    let request = String::from_utf8(bytes).map_err(|_| CallbackRejected)?;
    request
        .lines()
        .next()
        .ok_or(CallbackRejected)
        .map(str::to_owned)
}

struct Callback {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
}

fn parse_callback(request: &str) -> Result<Callback, CallbackRejected> {
    let mut parts = request.split_whitespace();
    if parts.next() != Some("GET") {
        return Err(CallbackRejected);
    }
    let path = parts.next().ok_or(CallbackRejected)?;
    let url = Url::parse(&format!("http://localhost{path}")).map_err(|_| CallbackRejected)?;
    if url.path() != "/oauth2callback" {
        return Err(CallbackRejected);
    }
    let mut params = HashMap::new();
    for (key, value) in url.query_pairs() {
        if matches!(key.as_ref(), "state" | "code" | "error")
            && params
                .insert(key.into_owned(), value.into_owned())
                .is_some()
        {
            return Err(CallbackRejected);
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
) -> Result<TokenResponse, FeedError> {
    let token = client
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("client_id", client_config.client_id.as_str()),
            ("client_secret", client_config.client_secret.as_str()),
            ("refresh_token", refresh_token),
            ("grant_type", "refresh_token"),
        ])
        .send()
        .map_err(|error| {
            logging::warn(format!(
                "oauth token refresh failed stage=request {}",
                net::error_detail(&error)
            ));
            FeedError::Request
        })?
        .error_for_status()
        .map_err(|error| {
            logging::warn(format!(
                "oauth token refresh failed stage=status {}",
                net::error_detail(&error)
            ));
            FeedError::Request
        })?
        .json::<TokenResponse>()
        .map_err(|error| {
            logging::warn(format!(
                "oauth token refresh failed stage=parse {}",
                net::error_detail(&error)
            ));
            FeedError::Request
        })?;
    Ok(token)
}

pub(crate) fn session_access(
    client: &Client,
    client_config: &OAuthClient,
    session: &Session,
) -> Result<String, FeedError> {
    let mut cached = session.access_token.lock().map_err(|_| {
        logging::error("oauth token cache failed stage=lock");
        FeedError::TokenCache
    })?;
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

pub(crate) fn revoke_token(token: &str) -> Result<(), FeedError> {
    crate::platform::net::http_client(crate::platform::net::HttpPreset::OAuthRevoke)
        .map_err(|_| FeedError::Request)?
        .post("https://oauth2.googleapis.com/revoke")
        .form(&[("token", token)])
        .send()
        .map_err(|error| {
            logging::warn(format!(
                "oauth token revoke failed stage=request {}",
                net::error_detail(&error)
            ));
            FeedError::Request
        })?
        .error_for_status()
        .map_err(|error| {
            logging::warn(format!(
                "oauth token revoke failed stage=status {}",
                net::error_detail(&error)
            ));
            FeedError::Request
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{begin_login, parse_callback, session_access, FeedError, OAuthClient, Session};
    use reqwest::blocking::Client;
    use std::{
        sync::atomic::AtomicBool,
        time::{Duration, Instant},
    };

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

    #[test]
    fn pending_login_builds_a_pkce_loopback_request_and_cancels() {
        let config = OAuthClient {
            client_id: "synthetic-client".into(),
            client_secret: "unused-secret".into(),
        };
        let (pending, url) = begin_login(&config).unwrap();
        assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        assert!(url.contains("client_id=synthetic-client"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("access_type=offline"));
        assert!(url.contains("prompt=consent"));
        let cancel = AtomicBool::new(true);
        assert!(matches!(
            pending.wait(&config, Some(&cancel)),
            Err(FeedError::SignInCancelled)
        ));
    }
}
