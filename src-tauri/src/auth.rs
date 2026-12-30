//! Google sign-in for a desktop app: the user's own browser, a one-time address
//! on this computer to come back to, and PKCE. What has to be kept is kept in
//! the system's credential store, never in a file.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use url::Url;

const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const SCOPE_OWN: &str = "https://www.googleapis.com/auth/drive.file";
const SCOPE_ALL: &str = "https://www.googleapis.com/auth/drive";
const PATIENCE: Duration = Duration::from_secs(300);

#[derive(Serialize)]
pub struct Account {
    configured: bool,
    signed_in: bool,
    all_docs: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Client {
    id: String,
    secret: String,
    all_docs: bool,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    expires_in: u64,
    refresh_token: Option<String>,
    #[serde(default)]
    scope: String,
}

#[derive(Deserialize)]
struct Refusal {
    error: String,
    #[serde(default)]
    error_description: String,
}

pub struct Auth {
    http: reqwest::Client,
    access: Mutex<Option<(String, Instant)>>,
    /// Counts sign-ins, so that a new one ends one that was left hanging.
    attempt: AtomicU32,
}

fn vault(name: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new("Graphlo", name).map_err(|e| e.to_string())
}
fn read(name: &str) -> Option<String> {
    vault(name).ok()?.get_password().ok()
}
fn write(name: &str, value: &str) -> Result<(), String> {
    vault(name)?.set_password(value).map_err(|e| format!("Could not save the sign-in: {e}"))
}
fn erase(name: &str) -> Result<(), String> {
    match vault(name)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}
fn client() -> Option<Client> {
    serde_json::from_str(&read("client")?).ok()
}

fn random() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier))
}

fn consent_url(client: &Client, back: &str, state: &str, verifier: &str) -> Url {
    let scope = if client.all_docs { SCOPE_ALL } else { SCOPE_OWN };
    Url::parse_with_params(
        "https://accounts.google.com/o/oauth2/v2/auth",
        [
            ("client_id", client.id.as_str()),
            ("redirect_uri", back),
            ("response_type", "code"),
            ("scope", scope),
            ("state", state),
            ("code_challenge", &challenge(verifier)),
            ("code_challenge_method", "S256"),
            ("access_type", "offline"),
            // Without this Google leaves out the refresh token the second time.
            ("prompt", "consent"),
        ],
    )
    .expect("a valid address")
}

/// The code in the request that the browser comes back with. `None` when the
/// request is about something else, such as an icon.
fn read_answer(request: &str, state: &str) -> Option<Result<String, String>> {
    let path = request.strip_prefix("GET ")?.split(' ').next()?;
    let url = Url::parse("http://127.0.0.1").ok()?.join(path).ok()?;
    let get = |k: &str| url.query_pairs().find(|(q, _)| q == k).map(|(_, v)| v.into_owned());
    if get("state")? != state {
        return None;
    }
    Some(match (get("code"), get("error")) {
        (Some(code), _) => Ok(code),
        (_, Some(e)) if e == "access_denied" => Err("Google was not given permission.".into()),
        (_, e) => Err(format!("Google did not sign you in: {}", e.unwrap_or_default())),
    })
}

async fn reply(mut stream: TcpStream, status: &str, text: &str) {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Graphlo</title>\
         <body style=\"font:18px system-ui;display:grid;place-items:center;height:90vh\"><p>{text}</p>"
    );
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all((head + &body).as_bytes()).await;
    let _ = stream.shutdown().await;
}

impl Auth {
    pub fn new() -> Auth {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build().unwrap_or_default();
        Auth { http, access: Mutex::new(None), attempt: AtomicU32::new(0) }
    }

    pub fn account(&self) -> Account {
        let c = client();
        Account {
            configured: c.is_some(),
            signed_in: c.is_some() && read("refresh").is_some(),
            all_docs: c.is_some_and(|c| c.all_docs),
        }
    }

    pub async fn sign_in(&self, new: Option<(String, String)>, all_docs: bool) -> Result<Account, String> {
        let client = match new {
            Some((id, secret)) => Client { id, secret, all_docs },
            None => Client { all_docs, ..client().ok_or("Enter a Google client first.")? },
        };
        let attempt = self.attempt.fetch_add(1, Ordering::SeqCst) + 1;
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let back = format!("http://127.0.0.1:{port}");
        let (state, verifier) = (random()?, random()?);
        open::that_detached(consent_url(&client, &back, &state, &verifier).as_str())
            .map_err(|e| format!("Could not open your browser: {e}"))?;

        let code = self.wait_for_code(listener, &state, attempt).await?;
        let tokens = self
            .request(&[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("client_id", &client.id),
                ("client_secret", &client.secret),
                ("redirect_uri", &back),
                ("code_verifier", &verifier),
            ])
            .await
            .map_err(|r| format!("Google did not accept the sign-in: {} {}", r.error, r.error_description))?;
        let wanted = if all_docs { SCOPE_ALL } else { SCOPE_OWN };
        if !tokens.scope.split(' ').any(|s| s == wanted) {
            return Err("The box that lets Graphlo use Google Drive was left unticked. Try again and tick it.".into());
        }
        let refresh = tokens.refresh_token.as_deref().ok_or("Google did not return a lasting sign-in.")?;
        write("client", &serde_json::to_string(&client).map_err(|e| e.to_string())?)?;
        write("refresh", refresh)?;
        self.keep(&tokens).await;
        Ok(self.account())
    }

    async fn wait_for_code(&self, listener: TcpListener, state: &str, attempt: u32) -> Result<String, String> {
        let end = Instant::now() + PATIENCE;
        while Instant::now() < end {
            if self.attempt.load(Ordering::SeqCst) != attempt {
                return Err("A newer sign-in took over.".into());
            }
            let Ok(Ok((mut stream, _))) = tokio::time::timeout(Duration::from_millis(500), listener.accept()).await
            else {
                continue;
            };
            let mut buf = vec![0u8; 8192];
            let read = tokio::time::timeout(Duration::from_secs(3), stream.read(&mut buf)).await;
            let n = read.ok().and_then(Result::ok).unwrap_or(0);
            match read_answer(&String::from_utf8_lossy(&buf[..n]), state) {
                None => reply(stream, "404 Not Found", "Nothing here.").await,
                Some(answer) => {
                    let text = match &answer {
                        Ok(_) => "You can close this tab and go back to Graphlo.",
                        Err(_) => "Graphlo was not connected. You can close this tab.",
                    };
                    reply(stream, "200 OK", text).await;
                    return answer;
                }
            }
        }
        Err("Nobody finished the sign-in in five minutes.".into())
    }

    async fn request(&self, form: &[(&str, &str)]) -> Result<Tokens, Refusal> {
        let other = |e: reqwest::Error| Refusal { error: "network".into(), error_description: e.without_url().to_string() };
        let res = self.http.post(TOKEN_URL).form(form).send().await.map_err(other)?;
        if res.status().is_success() {
            res.json().await.map_err(other)
        } else {
            Err(res.json().await.unwrap_or_else(other))
        }
    }

    async fn keep(&self, t: &Tokens) {
        // A minute early, so it cannot run out on the way to Google.
        let until = Instant::now() + Duration::from_secs(t.expires_in.saturating_sub(60));
        *self.access.lock().await = Some((t.access_token.clone(), until));
    }

    pub async fn access_token(&self, renew: bool) -> Result<String, String> {
        // Held to the end: many calls at once should cause one renewal.
        let mut access = self.access.lock().await;
        if let Some((token, until)) = access.as_ref() {
            if !renew && Instant::now() < *until {
                return Ok(token.clone());
            }
        }
        let (Some(c), Some(refresh)) = (client(), read("refresh")) else {
            return Err("signed out".into());
        };
        let form = [
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh.as_str()),
            ("client_id", &c.id),
            ("client_secret", &c.secret),
        ];
        match self.request(&form).await {
            Ok(t) => {
                let until = Instant::now() + Duration::from_secs(t.expires_in.saturating_sub(60));
                *access = Some((t.access_token.clone(), until));
                Ok(t.access_token)
            }
            Err(r) if r.error == "invalid_grant" => {
                *access = None;
                erase("refresh")?;
                Err("signed out".into())
            }
            // The page tells these two apart.
            Err(r) if r.error == "network" => Err("offline".into()),
            Err(r) => Err(format!("{} {}", r.error, r.error_description)),
        }
    }

    pub async fn sign_out(&self) -> Result<(), String> {
        *self.access.lock().await = None;
        if let Some(refresh) = read("refresh") {
            // Best effort: the sign-in is forgotten here either way.
            let _ = self.http.post("https://oauth2.googleapis.com/revoke").form(&[("token", refresh)]).send().await;
        }
        erase("refresh")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_matches_the_example_in_rfc_7636() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn only_the_answer_to_our_own_question_counts() {
        let ok = "GET /?state=abc&code=4%2F0x&scope=s HTTP/1.1\r\n";
        assert_eq!(read_answer(ok, "abc"), Some(Ok("4/0x".into())));
        assert_eq!(read_answer(ok, "other"), None);
        assert_eq!(read_answer("GET /favicon.ico HTTP/1.1\r\n", "abc"), None);
        assert!(matches!(read_answer("GET /?state=abc&error=access_denied HTTP/1.1", "abc"), Some(Err(_))));
    }

    #[test]
    fn asks_for_no_more_than_was_chosen() {
        let mut c = Client { id: "i".into(), secret: "s".into(), all_docs: false };
        let scope = |c: &Client| {
            let url = consent_url(c, "http://127.0.0.1:1", "st", "v");
            assert!(!url.as_str().contains("client_secret"));
            let scope = url.query_pairs().find(|(k, _)| k == "scope").map(|(_, v)| v.into_owned());
            scope
        };
        assert_eq!(scope(&c).as_deref(), Some(SCOPE_OWN));
        c.all_docs = true;
        assert_eq!(scope(&c).as_deref(), Some(SCOPE_ALL));
    }
}
