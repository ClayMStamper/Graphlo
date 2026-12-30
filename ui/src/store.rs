//! `localStorage`, as JSON.

use serde::{de::DeserializeOwned, Serialize};

fn storage() -> Option<web_sys::Storage> {
    leptos::prelude::window().local_storage().ok().flatten()
}
pub fn get<T: DeserializeOwned>(key: &str) -> Option<T> {
    serde_json::from_str(&storage()?.get_item(key).ok()??).ok()
}
pub fn set<T: Serialize>(key: &str, value: &T) {
    if let (Some(s), Ok(v)) = (storage(), serde_json::to_string(value)) {
        let _ = s.set_item(key, &v);
    }
}
pub fn remove(key: &str) {
    if let Some(s) = storage() {
        let _ = s.remove_item(key);
    }
}
pub fn keys(prefix: &str) -> Vec<String> {
    let Some(s) = storage() else { return vec![] };
    (0..s.length().unwrap_or(0))
        .filter_map(|i| s.key(i).ok().flatten())
        .filter(|k| k.starts_with(prefix))
        .collect()
}
