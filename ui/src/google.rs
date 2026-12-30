//! The Google side: a Google Doc is the workspace and its tabs are the pages.
//!
//! Nothing of Graphlo's own is ever written into a doc.

use crate::backend::{Edit, Error, Found, Renamed};
use crate::{images, shell};
use gloo_net::http::{Method, RequestBuilder};
use graphlo_core::doc::{Block, Doc};
use graphlo_core::gdoc::{self, Book};
use graphlo_core::sync::{self, Req};
use serde_json::{json, Value};
use std::cell::RefCell;

const FILES: &str = "https://www.googleapis.com/drive/v3/files";
const DOCS: &str = "https://docs.googleapis.com/v1/documents";
const DOC_TYPE: &str = "application/vnd.google-apps.document";
const FOLDER_TYPE: &str = "application/vnd.google-apps.folder";
const KIND: &str = "graphlo";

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
                enc("nextPageToken,files(id,name)")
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

fn found(v: &Value) -> Found {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    Found { id: s(&v["id"]), title: s(&v["name"]) }
}

/// New docs are gathered in one Drive folder so that they are easy to find.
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
            call(Method::POST, &format!("{FILES}?fields=id,name"), Some(&body)).await?
        }
    };
    let id = v["id"].as_str().unwrap_or("").to_string();
    FOLDER.set(Some(id.clone()));
    Ok(id)
}

/// Docs whose name has these words, the ones changed last first.
pub async fn docs(words: &str) -> Result<Vec<Found>, Error> {
    let mut q = format!("mimeType='{DOC_TYPE}' and trashed=false");
    let words = words.trim();
    if !words.is_empty() {
        q += &format!(" and name contains '{}'", words.replace('\\', "\\\\").replace('\'', "\\'"));
    }
    Ok(list(&q, "modifiedTime desc", Some(40)).await?.iter().map(found).collect())
}

pub async fn create_doc(title: &str) -> Result<Found, Error> {
    let body = json!({ "name": title, "mimeType": DOC_TYPE, "parents": [folder().await?] });
    Ok(found(&call(Method::POST, &format!("{FILES}?fields=id,name"), Some(&body)).await?))
}

pub async fn modified(doc: &str) -> Result<String, Error> {
    let v = call(Method::GET, &format!("{FILES}/{doc}?fields=modifiedTime,name"), None).await?;
    Ok(format!("{} {}", v["modifiedTime"], v["name"]))
}

pub async fn load(doc: &str) -> Result<Book, Error> {
    let url = format!("{DOCS}/{doc}?includeTabsContent=true");
    let with = format!("{url}&commentsViewMode=COMMENTS_VIEW_MODE_DEFAULT_FOR_CURRENT_ACCESS");
    let book = match call(Method::GET, &with, None).await {
        // The doc matters more than its comments.
        Err(Error::Refused(400 | 403, _)) => call(Method::GET, &url, None).await,
        other => other,
    };
    Ok(gdoc::parse_book(&book?))
}

async fn batch(doc: &str, requests: Vec<Value>, revision: Option<&str>) -> Result<Value, Error> {
    let mut body = json!({ "requests": requests });
    if let Some(r) = revision {
        body["writeControl"] = json!({ "requiredRevisionId": r });
    }
    call(Method::POST, &format!("{DOCS}/{doc}:batchUpdate"), Some(&body)).await
}

/// Adds to the comments, or changes one.
pub async fn annotate(doc: &str, request: Value, revision: Option<&str>) -> Result<(), Error> {
    let v = batch(doc, vec![request], revision).await?;
    if v["commentUpdateState"] == "ALL_FAILED_UNKNOWN_REASON" {
        return Err(Error::Other("Google Docs did not take the comment. Try again.".into()));
    }
    Ok(())
}

/// Writes one tab, and returns the whole doc as it is afterwards.
pub async fn save(
    doc: &str,
    tab: &str,
    edit: Edit<'_>,
    revision: Option<&str>,
) -> Result<(Book, Vec<Renamed>), Error> {
    let mut reqs = sync::plan(edit.base, edit.target, edit.gone);
    let images = reqs.iter().any(|r| matches!(r, Req::Image { .. }));
    if images {
        // Google takes a moved image from its own address, which runs out.
        let now = load(doc).await?;
        if now.revision.as_deref() != revision {
            return Err(Error::Conflict(Box::new(now)));
        }
        let page = now.tabs.iter().find(|t| t.0.id == tab).map(|t| &t.1);
        for r in &mut reqs {
            if let Req::Image { key, uri, .. } = r {
                let fresh = page.and_then(|p| p.atoms().find(|a| a.key == *key)).and_then(|a| a.image.clone());
                *uri = fresh.unwrap_or(std::mem::take(uri));
            }
        }
    }
    let mut renamed = vec![];
    if !reqs.is_empty() {
        // Our indexes only make sense against the revision we read.
        match batch(doc, reqs.iter().map(|r| r.to_json(tab)).collect(), revision).await {
            Ok(v) => {
                for (r, reply) in reqs.iter().zip(v["replies"].as_array().into_iter().flatten()) {
                    if let (Req::Image { key, .. }, Some(id)) = (r, reply["insertInlineImage"]["objectId"].as_str()) {
                        renamed.push((key.clone(), gdoc::image_key(id)));
                    }
                }
            }
            Err(Error::Refused(400, why)) => {
                let now = load(doc).await?;
                if now.revision.as_deref() != revision {
                    return Err(Error::Conflict(Box::new(now)));
                }
                return Err(if images { Error::Image(why) } else { Error::Refused(400, why) });
            }
            Err(e) => return Err(e),
        }
    }
    Ok((load(doc).await?, renamed))
}

/// Marks the docs that only carry an image. Drive shows it to nobody else.
const TEMPORARY: &str = "temporary";

pub async fn stage(image: &web_sys::Blob) -> Result<(String, String), Error> {
    let (data, size) = images::encode(image).await.map_err(Error::Other)?;
    let id = shell::upload_image(&data, size).await.map_err(|e| match e.as_str() {
        "signed out" => Error::SignedOut,
        "offline" => Error::Offline,
        _ => Error::Other(e),
    })?;
    let address = load(&id).await.map(|b| {
        b.tabs.iter().find_map(|(_, d)| d.atoms().find_map(|a| a.image.clone()).or_else(|| floating(d)))
    });
    match address {
        Ok(Some(uri)) => Ok((id, uri)),
        other => {
            unstage(&id).await;
            Err(other.err().unwrap_or(Error::Other("Google did not keep the image. Try another one.".into())))
        }
    }
}
fn floating(d: &Doc) -> Option<String> {
    d.blocks.iter().find_map(|b| if let Block::Opaque(o) = b { o.images.first().map(|p| p.src.clone()) } else { None })
}

/// Deletes a temporary doc. If that fails, `sweep` gets it some other time.
pub async fn unstage(id: &str) {
    let _ = call(Method::DELETE, &format!("{FILES}/{id}"), None).await;
}

/// Deletes temporary docs that were left behind, for one because Graphlo was
/// closed too soon. Recent ones may be in use on another computer.
pub async fn sweep() {
    let hour_ago = js_sys::Date::new(&(js_sys::Date::now() - 3_600_000.0).into());
    let time = String::from(hour_ago.to_iso_string());
    let q = format!(
        "mimeType='{DOC_TYPE}' and trashed=false and createdTime < '{}' and \
         appProperties has {{ key='{KIND}' and value='{TEMPORARY}' }}",
        time.split('.').next().unwrap_or_default()
    );
    for old in list(&q, "createdTime", Some(20)).await.unwrap_or_default() {
        unstage(&found(&old).id).await;
    }
}

pub async fn add(doc: &str, title: &str, parent: Option<&str>, index: usize) -> Result<String, Error> {
    let mut props = json!({ "title": title, "index": index });
    if let Some(p) = parent {
        props["parentTabId"] = json!(p);
    }
    let v = batch(doc, vec![json!({ "addDocumentTab": { "tabProperties": props } })], None).await?;
    v["replies"][0]["addDocumentTab"]["tabProperties"]["tabId"]
        .as_str()
        .map(Into::into)
        .ok_or_else(|| Error::Other("Google Docs did not say which tab it added.".into()))
}

pub async fn rename(doc: &str, tab: &str, title: &str) -> Result<(), Error> {
    update_tab(doc, json!({ "tabId": tab, "title": title }), "title").await
}

pub async fn place(doc: &str, tab: &str, parent: Option<&str>, index: usize) -> Result<(), Error> {
    // Naming the parent in `fields` but leaving it out means the top level.
    let mut props = json!({ "tabId": tab, "index": index });
    if let Some(p) = parent {
        props["parentTabId"] = json!(p);
    }
    update_tab(doc, props, "parentTabId,index").await
}

async fn update_tab(doc: &str, props: Value, fields: &str) -> Result<(), Error> {
    let req = json!({ "updateDocumentTabProperties": { "tabProperties": props, "fields": fields } });
    batch(doc, vec![req], None).await.map(drop)
}

pub async fn delete(doc: &str, tab: &str) -> Result<(), Error> {
    batch(doc, vec![json!({ "deleteTab": { "tabId": tab } })], None).await.map(drop)
}
