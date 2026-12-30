#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod auth;

use auth::{Account, Auth};
use tauri::{Manager, State};

#[tauri::command]
fn account(auth: State<Auth>) -> Account {
    auth.account()
}

#[tauri::command]
async fn sign_in(
    auth: State<'_, Auth>,
    client_id: Option<String>,
    client_secret: Option<String>,
    all_docs: bool,
) -> Result<Account, String> {
    auth.sign_in(client_id.zip(client_secret), all_docs).await
}

#[tauri::command]
async fn sign_out(auth: State<'_, Auth>) -> Result<(), String> {
    auth.sign_out().await
}

#[tauri::command]
async fn access_token(auth: State<'_, Auth>, renew: bool) -> Result<String, String> {
    auth.access_token(renew).await
}

/// Opens a link in the user's own browser. Links come out of documents, so
/// only the kinds that belong in a browser get through.
#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    let parsed = url::Url::parse(&url).map_err(|e| e.to_string())?;
    if !matches!(parsed.scheme(), "https" | "http" | "mailto") {
        return Err("Graphlo only opens web and mail links.".into());
    }
    open::that_detached(parsed.as_str()).map_err(|e| e.to_string())
}

fn main() {
    tauri::Builder::default()
        // Two windows would fight over the same unsaved drafts.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .manage(Auth::new())
        .invoke_handler(tauri::generate_handler![account, sign_in, sign_out, access_token, open_url])
        .run(tauri::generate_context!())
        .expect("Graphlo could not start");
}
