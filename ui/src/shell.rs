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

async fn call<T: DeserializeOwned>(cmd: &str, args: Value) -> Result<T, String> {
    if !is_desktop() {
        return Err("This needs the Graphlo desktop app.".into());
    }
    let args = js_sys::JSON::parse(&args.to_string()).unwrap_or(JsValue::UNDEFINED);
    let out = invoke(cmd, args)
        .await
        .map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))?;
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
