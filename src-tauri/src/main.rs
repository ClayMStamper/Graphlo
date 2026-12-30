#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod auth;
mod chats;
mod image;
mod update;
mod upload;

use ai::{Ask, Runs};
use auth::{Account, Auth};
use tauri::{AppHandle, Manager, State};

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

/// The bytes of an image in a doc.
#[tauri::command]
async fn image(auth: State<'_, Auth>, url: String) -> Result<tauri::ipc::Response, String> {
    image::fetch(&auth, &url).await.map(tauri::ipc::Response::new)
}

/// Takes an image as base64, and returns the temporary doc that it is in.
#[tauri::command]
async fn upload_image(auth: State<'_, Auth>, data: String, width: u32, height: u32) -> Result<String, String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| e.to_string())?;
    upload::upload(&auth, &bytes, (width, height)).await
}

fn chat_folder(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("chats"))
}

#[tauri::command]
async fn chats_list(app: AppHandle, book: String) -> Result<Vec<chats::Entry>, String> {
    chats::list(&chat_folder(&app)?, &book)
}

#[tauri::command]
async fn chat_read(app: AppHandle, book: String, id: String) -> Result<String, String> {
    chats::read(&chat_folder(&app)?, &book, &id)
}

// Not async: two saves of a chat have to happen in order.
#[tauri::command]
fn chat_write(app: AppHandle, book: String, id: String, text: String) -> Result<(), String> {
    chats::write(&chat_folder(&app)?, &book, &id, &text)
}

#[tauri::command]
fn chat_delete(app: AppHandle, book: String, id: String) -> Result<(), String> {
    chats::delete(&chat_folder(&app)?, &book, &id)
}

#[tauri::command]
fn ai_services() -> Vec<ai::Description> {
    ai::services()
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn ai_start(
    app: AppHandle,
    runs: State<'_, Runs>,
    service: String,
    model: String,
    effort: String,
    session: Option<String>,
    instructions: String,
    prompt: String,
) -> Result<u32, String> {
    let folder = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("chat");
    runs.start(&service, Ask { model, effort, session }, &instructions, prompt, &folder).await
}

#[tauri::command]
async fn ai_next(runs: State<'_, Runs>, run: u32) -> Result<Vec<ai::Event>, String> {
    Ok(runs.next(run).await)
}

#[tauri::command]
fn ai_stop(runs: State<Runs>, run: u32) {
    runs.stop(run);
}

#[tauri::command]
fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[tauri::command]
async fn update_check() -> Result<update::Versions, String> {
    update::check().await
}

#[tauri::command]
async fn update_install(app: AppHandle) -> Result<(), String> {
    update::install().await?;
    app.exit(0);
    Ok(())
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
        .manage(Runs::default())
        .invoke_handler(tauri::generate_handler![
            account,
            sign_in,
            sign_out,
            access_token,
            open_url,
            image,
            upload_image,
            chats_list,
            chat_read,
            chat_write,
            chat_delete,
            ai_services,
            ai_start,
            ai_next,
            ai_stop,
            app_version,
            update_check,
            update_install
        ])
        .run(tauri::generate_context!())
        .expect("Graphlo could not start");
}
