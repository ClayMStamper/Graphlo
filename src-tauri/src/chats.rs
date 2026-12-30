//! Keeps chats as files in the app's own folder: one folder for each doc, one
//! file for each chat. What is in them is up to `core/src/thread.rs`; the few
//! fields that are read here are there in every version.

use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Serialize)]
pub struct Entry {
    id: String,
    title: String,
    updated: f64,
}

/// A name that cannot lead out of the folder.
fn safe(name: &str) -> Result<&str, String> {
    let ok = !name.is_empty() && name.len() <= 128 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
    ok.then_some(name).ok_or("That is not the name of a chat.".into())
}

fn file(root: &Path, book: &str, id: &str) -> Result<PathBuf, String> {
    Ok(root.join(safe(book)?).join(format!("{}.json", safe(id)?)))
}

/// The chats about one doc, the last used first.
pub fn list(root: &Path, book: &str) -> Result<Vec<Entry>, String> {
    let Ok(files) = fs::read_dir(root.join(safe(book)?)) else { return Ok(vec![]) };
    let mut out: Vec<Entry> = files
        .flatten()
        .filter_map(|f| {
            let path = f.path();
            let id = path.file_name()?.to_str()?.strip_suffix(".json")?.to_string();
            safe(&id).ok()?;
            // One that cannot be read is left alone. A later version may.
            let v: Value = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
            let title = v["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("Untitled chat").to_string();
            Some(Entry { id, title, updated: v["updated"].as_f64().unwrap_or(0.0) })
        })
        .collect();
    out.sort_by(|a, b| b.updated.total_cmp(&a.updated));
    Ok(out)
}

pub fn read(root: &Path, book: &str, id: &str) -> Result<String, String> {
    fs::read_to_string(file(root, book, id)?).map_err(|e| format!("Could not open this chat: {e}"))
}

pub fn write(root: &Path, book: &str, id: &str, text: &str) -> Result<(), String> {
    let path = file(root, book, id)?;
    let part = path.with_extension("part");
    let lost = |e: std::io::Error| format!("Could not save this chat: {e}");
    fs::create_dir_all(path.parent().unwrap_or(root)).map_err(lost)?;
    // In one go, so that a crash leaves the old one.
    fs::write(&part, text).map_err(lost)?;
    fs::rename(&part, &path).map_err(lost)
}

pub fn delete(root: &Path, book: &str, id: &str) -> Result<(), String> {
    match fs::remove_file(file(root, book, id)?) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("Could not delete this chat: {e}")),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chats_stay_with_their_doc() {
        let root = std::env::temp_dir().join(format!("graphlo-chats-{}", std::process::id()));
        let chat = |title: &str, at: u32| format!(r#"{{"title":"{title}","updated":{at},"new":1}}"#);
        write(&root, "doc_1", "a", &chat("Old", 1)).unwrap();
        write(&root, "doc_1", "b", &chat("New", 2)).unwrap();
        write(&root, "doc-2", "c", &chat("Other", 3)).unwrap();
        write(&root, "doc_1", "a", &chat("Older", 1)).unwrap();
        fs::write(root.join("doc_1/broken.json"), "{").unwrap();
        let titles = |b: &str| list(&root, b).unwrap().into_iter().map(|e| e.title).collect::<Vec<_>>();
        assert_eq!(titles("doc_1"), ["New", "Older"]);
        assert_eq!(titles("doc-2"), ["Other"]);
        assert!(titles("none").is_empty());
        assert_eq!(read(&root, "doc_1", "b").unwrap(), chat("New", 2));
        delete(&root, "doc_1", "b").unwrap();
        delete(&root, "doc_1", "b").unwrap();
        assert_eq!(titles("doc_1"), ["Older"]);
        assert!(root.join("doc_1/broken.json").exists());
        for bad in ["", "..", "a/b", "a\\b", "c:", "a.b"] {
            assert!(read(&root, bad, "a").is_err() && write(&root, "doc_1", bad, "").is_err(), "{bad}");
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
