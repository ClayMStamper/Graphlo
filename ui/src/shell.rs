//! What the desktop shell does for the page: signing in, and opening links in
//! the real browser. In a plain browser tab there is no shell and only the
//! sample workspace is available.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch, js_namespace = ["window", "__TAURI__", "core"])]
    async fn invoke(cmd: &str, args: JsValue) -> Result<JsValue, JsValue>;
}

pub fn is_desktop() -> bool {
    js_sys::Reflect::has(&leptos::prelude::window(), &"__TAURI__".into()).unwrap_or(false)
}

async fn raw(cmd: &str, args: Value) -> Result<JsValue, String> {
    if !is_desktop() {
        return Err("This needs the Graphlo desktop app.".into());
    }
    let args = js_sys::JSON::parse(&args.to_string()).unwrap_or(JsValue::UNDEFINED);
    invoke(cmd, args).await.map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))
}

async fn call<T: DeserializeOwned>(cmd: &str, args: Value) -> Result<T, String> {
    let out = raw(cmd, args).await?;
    let text = js_sys::JSON::stringify(&out).ok().and_then(|s| s.as_string()).unwrap_or("null".into());
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Account {
    /// A Google client ID has been entered on this computer.
    pub configured: bool,
    pub signed_in: bool,
    /// Graphlo may see docs it did not create.
    pub all_docs: bool,
}

pub async fn account() -> Result<Account, String> {
    call("account", json!({})).await
}

pub async fn sign_in(client: Option<(String, String)>, all_docs: bool) -> Result<Account, String> {
    let (id, secret) = client.unzip();
    call("sign_in", json!({ "clientId": id, "clientSecret": secret, "allDocs": all_docs })).await
}

pub async fn sign_out() -> Result<(), String> {
    call("sign_out", json!({})).await
}

pub async fn access_token(renew: bool) -> Result<String, String> {
    call("access_token", json!({ "renew": renew })).await
}

pub fn open_url(url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://") || url.starts_with("mailto:")) {
        return;
    }
    if is_desktop() {
        let url = url.to_string();
        leptos::task::spawn_local(async move {
            let _ = call::<()>("open_url", json!({ "url": url })).await;
        });
    } else {
        let _ = leptos::prelude::window().open_with_url_and_target_and_features(url, "_blank", "noopener");
    }
}

/// The bytes of an image in a doc.
pub async fn image(url: &str) -> Result<js_sys::Uint8Array, String> {
    raw("image", json!({ "url": url })).await.map(|b| js_sys::Uint8Array::new(&b))
}

/// Takes base64. Returns the temporary doc that the image is in.
pub async fn upload_image(data: &str, (width, height): (u32, u32)) -> Result<String, String> {
    call("upload_image", json!({ "data": data, "width": width, "height": height })).await
}

/// A saved chat, for a list.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ChatEntry {
    pub id: String,
    pub title: String,
    pub updated: f64,
}
pub async fn chats_list(book: &str) -> Result<Vec<ChatEntry>, String> {
    call("chats_list", json!({ "book": book })).await
}
pub async fn chat_read(book: &str, id: &str) -> Result<String, String> {
    call("chat_read", json!({ "book": book, "id": id })).await
}
pub async fn chat_write(book: &str, id: &str, text: &str) -> Result<(), String> {
    call("chat_write", json!({ "book": book, "id": id, "text": text })).await
}
pub async fn chat_delete(book: &str, id: &str) -> Result<(), String> {
    call("chat_delete", json!({ "book": book, "id": id })).await
}

/// An AI service that the chat can use.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Service {
    pub id: String,
    pub name: String,
    /// What is missing before it can be used, if anything.
    pub help: String,
    /// Id and name.
    pub models: Vec<(String, String)>,
    pub efforts: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Session { id: String },
    Thinking,
    /// The conversation to go on with is no longer there.
    Lost,
    Text { text: String },
    Failed { message: String },
}

pub struct Ask<'a> {
    pub service: &'a str,
    pub model: &'a str,
    pub effort: &'a str,
    pub session: Option<&'a str>,
    pub instructions: &'a str,
    pub prompt: &'a str,
}

pub async fn ai_services() -> Result<Vec<Service>, String> {
    call("ai_services", json!({})).await
}
pub async fn ai_start(a: Ask<'_>) -> Result<u32, String> {
    let args = json!({
        "service": a.service, "model": a.model, "effort": a.effort, "session": a.session,
        "instructions": a.instructions, "prompt": a.prompt,
    });
    call("ai_start", args).await
}
/// Waits for more of an answer. Nothing more means that it is finished.
pub async fn ai_next(run: u32) -> Result<Vec<Event>, String> {
    call("ai_next", json!({ "run": run })).await
}
pub async fn ai_stop(run: u32) {
    let _ = call::<()>("ai_stop", json!({ "run": run })).await;
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Versions {
    pub newer: Option<String>,
    pub installs: bool,
}
pub async fn app_version() -> Result<String, String> {
    call("app_version", json!({})).await
}
pub async fn update_check() -> Result<Versions, String> {
    call("update_check", json!({})).await
}
/// Closes the app when it works.
pub async fn update_install() -> Result<(), String> {
    call("update_install", json!({})).await
}
