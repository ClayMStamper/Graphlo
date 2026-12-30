//! Pages kept as real Google Docs.
//!
//! A page is a Doc whose Drive `appProperties` mark it as one and name its
//! parent. Nothing is ever written into the document to hold the hierarchy.

use crate::backend::{Error, Found};
use crate::shell;
use gloo_net::http::{Method, RequestBuilder};
use graphlo_core::doc::Doc;
use graphlo_core::gdoc::{self, Remote};
use graphlo_core::sync;
use graphlo_core::tree::Page;
use serde_json::{json, Value};
use std::cell::RefCell;

const FILES: &str = "https://www.googleapis.com/drive/v3/files";
const DOCS: &str = "https://docs.googleapis.com/v1/documents";
const DOC_TYPE: &str = "application/vnd.google-apps.document";
const FOLDER_TYPE: &str = "application/vnd.google-apps.folder";
const FIELDS: &str = "id,name,modifiedTime,appProperties";

const KIND: &str = "graphlo";
const PARENT: &str = "graphloParent";
const ORDER: &str = "graphloOrder";

thread_local! {
    static FOLDER: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub fn forget() {
    FOLDER.take();
}

fn enc(s: &str) -> String {
    js_sys::encode_uri_component(s).into()
}

async fn call(method: Method, url: &str, body: Option<&Value>) -> Result<Value, Error> {
    let mut renewed = false;
    let mut wait = 1000;
    loop {
        let token = shell::access_token(renewed).await.map_err(|e| match e.as_str() {
            "signed out" => Error::SignedOut,
            "offline" => Error::Offline,
            _ => Error::Other(e),
        })?;
        let req = RequestBuilder::new(url)
            .method(method.clone())
            .header("Authorization", &format!("Bearer {token}"));
        let sent = match body {
            Some(b) => req.json(b).map_err(|e| Error::Other(e.to_string()))?.send().await,
            None => req.send().await,
        };
        let res = sent.map_err(|_| Error::Offline)?;
        if res.ok() {
            return Ok(res.json().await.unwrap_or(Value::Null));
        }
        match res.status() {
            401 if !renewed => {
                renewed = true;
                continue;
            }
            401 => return Err(Error::SignedOut),
            429 | 503 if wait <= 8000 => {
                gloo_timers::future::TimeoutFuture::new(wait).await;
                wait *= 2;
                continue;
            }
            status => {
                let v: Value = res.json().await.unwrap_or(Value::Null);
                let why = v["error"]["message"].as_str().unwrap_or("no reason given").to_string();
                return Err(if status == 404 { Error::Gone } else { Error::Refused(status, why) });
            }
        }
    }
}

async fn list(q: &str, order: &str, max: Option<usize>) -> Result<Vec<Value>, Error> {
    let mut out: Vec<Value> = vec![];
    let mut page = String::new();
    loop {
        let size = max.unwrap_or(1000);
        let v = call(
            Method::GET,
            &format!(
                "{FILES}?q={}&pageSize={size}&orderBy={}&fields={}{page}",
                enc(q),
                enc(order),
                enc(&format!("nextPageToken,files({FIELDS})"))
            ),
            None,
        )
        .await?;
        out.extend(v["files"].as_array().cloned().unwrap_or_default());
        match v["nextPageToken"].as_str() {
            Some(t) if max.is_none_or(|m| out.len() < m) => page = format!("&pageToken={}", enc(t)),
            _ => return Ok(out),
        }
    }
}

fn page(v: &Value) -> Page {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let props = &v["appProperties"];
    Page {
        id: s(&v["id"]),
        title: s(&v["name"]),
        parent: props[PARENT].as_str().filter(|p| !p.is_empty()).map(Into::into),
        // A doc that someone dropped into the folder has no place yet: last.
        order: props[ORDER].as_str().and_then(|o| o.parse().ok()).unwrap_or(1e9),
        version: s(&v["modifiedTime"]),
    }
}

/// New pages are gathered in one Drive folder so that they are easy to find.
async fn folder() -> Result<String, Error> {
    if let Some(id) = FOLDER.with_borrow(Clone::clone) {
        return Ok(id);
    }
    let q = format!(
        "mimeType='{FOLDER_TYPE}' and trashed=false and appProperties has {{ key='{KIND}' and value='folder' }}"
    );
    let found = list(&q, "createdTime", Some(1)).await?;
    let v = match found.into_iter().next() {
        Some(v) => v,
        None => {
            let body = json!({ "name": "Graphlo", "mimeType": FOLDER_TYPE, "appProperties": { KIND: "folder" } });
            call(Method::POST, &format!("{FILES}?fields={}", enc(FIELDS)), Some(&body)).await?
        }
    };
    let id = v["id"].as_str().unwrap_or("").to_string();
    FOLDER.set(Some(id.clone()));
    Ok(id)
}

pub async fn pages() -> Result<Vec<Page>, Error> {
    let folder = folder().await?;
    let q = format!(
        "mimeType='{DOC_TYPE}' and trashed=false and \
         (appProperties has {{ key='{KIND}' and value='page' }} or '{folder}' in parents)"
    );
    Ok(list(&q, "createdTime", None).await?.iter().map(page).collect())
}

pub async fn create(title: &str, parent: Option<&str>, order: f64) -> Result<Page, Error> {
    let mut props = json!({ KIND: "page", ORDER: order.to_string() });
    if let Some(p) = parent {
        props[PARENT] = json!(p);
    }
    let body = json!({
        "name": title, "mimeType": DOC_TYPE, "parents": [folder().await?], "appProperties": props,
    });
    Ok(page(&call(Method::POST, &format!("{FILES}?fields={}", enc(FIELDS)), Some(&body)).await?))
}

async fn patch(id: &str, body: Value) -> Result<(), Error> {
    call(Method::PATCH, &format!("{FILES}/{id}?fields=id"), Some(&body)).await.map(drop)
}

pub async fn rename(id: &str, title: &str) -> Result<(), Error> {
    patch(id, json!({ "name": title })).await
}

pub async fn place(id: &str, parent: Option<&str>, order: f64) -> Result<(), Error> {
    // `null` removes a property.
    patch(id, json!({ "appProperties": { KIND: "page", PARENT: parent, ORDER: order.to_string() } })).await
}

pub async fn trash(id: &str) -> Result<(), Error> {
    patch(id, json!({ "trashed": true })).await
}

pub async fn find(words: &str) -> Result<Vec<Found>, Error> {
    let mut q = format!("mimeType='{DOC_TYPE}' and trashed=false");
    let words = words.trim();
    if !words.is_empty() {
        q += &format!(" and name contains '{}'", words.replace('\\', "\\\\").replace('\'', "\\'"));
    }
    let found = list(&q, "modifiedTime desc", Some(40)).await?;
    Ok(found
        .iter()
        .map(page)
        .map(|p| Found { id: p.id, title: p.title })
        .collect())
}

pub async fn load(id: &str) -> Result<Remote, Error> {
    Ok(gdoc::parse(&call(Method::GET, &format!("{DOCS}/{id}"), None).await?))
}

pub async fn save(id: &str, base: &Doc, target: &Doc, revision: Option<&str>) -> Result<Remote, Error> {
    let reqs: Vec<Value> = sync::plan(base, target).iter().map(|r| r.to_json()).collect();
    if !reqs.is_empty() {
        let mut body = json!({ "requests": reqs });
        if let Some(r) = revision {
            // Our indexes only make sense against the revision we read.
            body["writeControl"] = json!({ "requiredRevisionId": r });
        }
        if let Err(e) = call(Method::POST, &format!("{DOCS}/{id}:batchUpdate"), Some(&body)).await {
            if let Error::Refused(400, _) = e {
                let now = load(id).await?;
                if now.revision.as_deref() != revision {
                    return Err(Error::Conflict(Box::new(now)));
                }
            }
            return Err(e);
        }
    }
    load(id).await
}
