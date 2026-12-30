//! Fetches the images of a doc. The web view cannot be relied on for it: it
//! says which page is asking, and has no Google sign-in to show.

use crate::auth::Auth;
use reqwest::header::CONTENT_TYPE;
use std::time::Duration;
use url::{Host, Url};

const MOST: usize = 64 * 1024 * 1024;

/// Addresses come out of documents, so none that lead into this computer or
/// its network by name or number.
fn address(url: &str) -> Result<Url, String> {
    let u = Url::parse(url).map_err(|_| "its address makes no sense")?;
    let public = |d: &str| d.contains('.') && ![".local", ".internal", ".localhost"].iter().any(|e| d.ends_with(e));
    match u.host() {
        Some(Host::Domain(d)) if u.scheme() == "https" && public(d) => Ok(u),
        _ => Err("its address is not on the web".into()),
    }
}

/// Only Google may see the sign-in.
fn is_google(u: &Url) -> bool {
    let own = |d: &str| ["google.com", "googleusercontent.com"].iter().any(|g| d == *g || d.ends_with(&format!(".{g}")));
    u.scheme() == "https" && u.port().is_none() && u.domain().is_some_and(own)
}

async fn get(http: &reqwest::Client, url: &Url, token: Option<&str>) -> Result<Vec<u8>, String> {
    let host = url.domain().unwrap_or_default();
    let mut ask = http.get(url.clone());
    if let Some(t) = token {
        ask = ask.bearer_auth(t);
    }
    let lost = |e: reqwest::Error| format!("{host} could not be reached ({})", e.without_url());
    let mut r = ask.send().await.map_err(lost)?;
    if !r.status().is_success() {
        return Err(format!("{host} answered {}", r.status()));
    }
    let kind = r.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("nothing").to_string();
    if !kind.starts_with("image/") {
        return Err(format!("{host} sent {kind} instead of an image"));
    }
    let mut bytes = vec![];
    while let Some(some) = r.chunk().await.map_err(lost)? {
        bytes.extend_from_slice(&some);
        if bytes.len() > MOST {
            return Err("it is too large".into());
        }
    }
    Ok(bytes)
}

pub async fn fetch(auth: &Auth, url: &str) -> Result<Vec<u8>, String> {
    let url = address(url)?;
    let http = reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    let first = get(&http, &url, None).await;
    if first.is_ok() || !is_google(&url) {
        return first;
    }
    match auth.access_token(false).await {
        // Dropped by itself if this is sent on to another host.
        Ok(token) => get(&http, &url, Some(&token)).await,
        Err(_) => first,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_addresses_and_only_google_sees_the_sign_in() {
        for ok in ["https://lh7-rt.googleusercontent.com/docsz/a?key=b", "https://docs.google.com/x", "https://a.example/x.png"] {
            assert!(address(ok).is_ok(), "{ok}");
        }
        for no in ["http://lh3.googleusercontent.com/a", "https://127.0.0.1/a", "https://[::1]/a", "https://localhost/a",
            "https://2130706433/a", "https://printer/a", "https://nas.local/a", "file:///c:/a.png", "data:image/png,a"] {
            assert!(address(no).is_err(), "{no}");
        }
        let google = |u: &str| is_google(&Url::parse(u).unwrap());
        assert!(google("https://lh3.googleusercontent.com/a") && google("https://docs.google.com/a"));
        for no in ["https://googleusercontent.com.evil.example/a", "https://evilgoogle.com/a", "http://docs.google.com/a",
            "https://docs.google.com:8443/a", "https://docs.google.com@evil.example/a"] {
            assert!(!google(no), "{no}");
        }
    }

    #[tokio::test]
    #[ignore = "needs the network"]
    async fn gets_an_image_and_says_why_not() {
        let logo = "https://www.google.com/images/branding/googlelogo/1x/googlelogo_color_272x92dp.png";
        let http = reqwest::Client::new();
        assert!(get(&http, &address(logo).unwrap(), None).await.unwrap().starts_with(b"\x89PNG"));
        let page = get(&http, &address("https://www.google.com/").unwrap(), None).await.unwrap_err();
        assert!(page.contains("text/html"), "{page}");
        let gone = get(&http, &address("https://lh3.googleusercontent.com/nothing-here").unwrap(), None).await.unwrap_err();
        assert!(gone.contains("answered 4"), "{gone}");
    }
}
