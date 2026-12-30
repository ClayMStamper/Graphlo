//! AI services for the chat, each through a program that the user already has
//! and is signed in to.
//!
//! To add one: implement `Service`, and list it in `SERVICES`. A service only
//! turns a prompt into text. What Graphlo does with the text is the same for
//! all of them (`core/src/assist.rs`), so it needs no tools, and gets none.

use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

pub trait Service: Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// The program's file name, without an extension.
    fn program(&self) -> &'static str;
    /// What to do when the program is not there.
    fn help(&self) -> &'static str;
    /// Id and name. An empty id leaves the choice to the service.
    fn models(&self) -> &'static [(&'static str, &'static str)];
    fn efforts(&self) -> &'static [(&'static str, &'static str)];
    fn arguments(&self, ask: &Ask, instructions: &Path) -> Vec<String>;
    /// Reads one line of what the program prints.
    fn read(&self, line: &str) -> Vec<Event>;
}

static SERVICES: [&dyn Service; 1] = [&ClaudeCode];

pub struct Ask {
    pub model: String,
    pub effort: String,
    /// The conversation to go on with.
    pub session: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Session { id: String },
    Thinking,
    Text { text: String },
    /// The conversation to go on with is no longer there.
    Lost,
    Failed { message: String },
}

struct ClaudeCode;

impl Service for ClaudeCode {
    fn id(&self) -> &'static str {
        "claude"
    }
    fn name(&self) -> &'static str {
        "Claude"
    }
    fn program(&self) -> &'static str {
        "claude"
    }
    fn help(&self) -> &'static str {
        "Install Claude Code from claude.com/claude-code, run `claude` once in a terminal to sign in, then try again."
    }
    fn models(&self) -> &'static [(&'static str, &'static str)] {
        &[("", "Default model"), ("fable", "Fable"), ("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku")]
    }
    fn efforts(&self) -> &'static [(&'static str, &'static str)] {
        &[
            ("", "Default effort"),
            ("low", "Low effort"),
            ("medium", "Medium effort"),
            ("high", "High effort"),
            ("xhigh", "Extra high effort"),
            ("max", "Max effort"),
        ]
    }
    fn arguments(&self, ask: &Ask, instructions: &Path) -> Vec<String> {
        let mut out: Vec<String> = [
            "-p",
            "--output-format=stream-json",
            "--verbose",
            "--include-partial-messages",
            // No tools, no servers, none of the user's hooks or project rules.
            "--tools=",
            "--strict-mcp-config",
            "--setting-sources=",
            "--disable-slash-commands",
            "--system-prompt-file",
        ]
        .map(String::from)
        .into();
        out.push(instructions.to_string_lossy().into_owned());
        for (flag, value) in [("model", &ask.model), ("effort", &ask.effort)] {
            if !value.is_empty() {
                out.push(format!("--{flag}={value}"));
            }
        }
        out.extend(ask.session.iter().map(|s| format!("--resume={s}")));
        out
    }
    fn read(&self, line: &str) -> Vec<Event> {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return vec![] };
        let text = |v: &Value| v.as_str().unwrap_or("").to_string();
        match v["type"].as_str() {
            Some("system") if v["subtype"] == "init" => vec![Event::Session { id: text(&v["session_id"]) }],
            Some("stream_event") => match v["event"]["delta"]["type"].as_str() {
                Some("text_delta") => vec![Event::Text { text: text(&v["event"]["delta"]["text"]) }],
                Some("thinking_delta") => vec![Event::Thinking],
                _ => vec![],
            },
            Some("result") if v["is_error"] == true => {
                let errors: Vec<&str> = v["errors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                if errors.iter().any(|e| e.contains("No conversation found")) {
                    return vec![Event::Lost];
                }
                let mut said = text(&v["result"]);
                if said.is_empty() {
                    said = errors.join(" ");
                }
                let message = if said.is_empty() { "Claude could not answer.".into() } else { said };
                vec![Event::Failed { message }]
            }
            _ => vec![],
        }
    }
}

/// Finds a program in PATH, or where installers put it that did not tell PATH:
/// an app started from the Mac's Dock gets a very short one.
fn find(program: &str) -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let mut folders: Vec<PathBuf> =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    folders.extend(home.iter().map(|h| h.join(".local/bin")));
    if cfg!(windows) {
        folders.extend(std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("npm")));
        folders.extend(std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Microsoft/WinGet/Links")));
    } else {
        folders.extend(home.iter().map(|h| h.join(".claude/local")));
        folders.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    }
    let names: &[&str] = if cfg!(windows) { &[".exe", ".cmd"] } else { &[""] };
    folders
        .iter()
        // A relative entry would mean whatever folder we happen to be in.
        .filter(|f| f.is_absolute())
        .flat_map(|f| names.iter().map(move |n| f.join(format!("{program}{n}"))))
        .find(|p| p.is_file())
}

#[derive(Serialize)]
pub struct Description {
    id: &'static str,
    name: &'static str,
    /// Empty when it can be used.
    help: &'static str,
    models: &'static [(&'static str, &'static str)],
    efforts: &'static [(&'static str, &'static str)],
}

pub fn services() -> Vec<Description> {
    SERVICES
        .iter()
        .map(|s| Description {
            id: s.id(),
            name: s.name(),
            help: if find(s.program()).is_some() { "" } else { s.help() },
            models: s.models(),
            efforts: s.efforts(),
        })
        .collect()
}

struct Run {
    events: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Event>>>,
    task: tokio::task::AbortHandle,
}

#[derive(Default)]
pub struct Runs {
    next: AtomicU32,
    open: Mutex<HashMap<u32, Run>>,
}

impl Runs {
    /// Starts an answer and returns its number.
    pub async fn start(
        &self,
        service: &str,
        ask: Ask,
        instructions: &str,
        prompt: String,
        folder: &Path,
    ) -> Result<u32, String> {
        let service = *SERVICES.iter().find(|s| s.id() == service).ok_or("There is no such AI service.")?;
        let known = |list: &[(&str, &str)], v: &str| list.iter().any(|(id, _)| *id == v);
        if !known(service.models(), &ask.model) || !known(service.efforts(), &ask.effort) {
            return Err("There is no such model or effort.".into());
        }
        if ask.session.as_ref().is_some_and(|s| s.is_empty() || !s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')) {
            return Err("That conversation cannot be continued.".into());
        }
        let program = find(service.program()).ok_or(service.help())?;
        // A folder of its own, so that no project's files come into it.
        let folder = folder.join(service.id());
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let file = folder.join("instructions.md");
        std::fs::write(&file, instructions).map_err(|e| e.to_string())?;

        let mut command = Command::new(program);
        command
            .args(service.arguments(&ask, &file))
            .current_dir(&folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // No console window.
        let mut child = command.spawn().map_err(|e| format!("Could not start {}: {e}", service.name()))?;
        let (Some(mut input), Some(output), Some(mut errors)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(format!("Could not talk to {}.", service.name()));
        };

        let (tx, rx) = mpsc::unbounded_channel();
        // Dropping the task ends the program with it.
        let task = tokio::spawn(async move {
            let write = async move {
                let _ = input.write_all(prompt.as_bytes()).await;
            };
            let mut said = String::new();
            let complain = async { errors.read_to_string(&mut said).await };
            let read = async {
                let mut failed = false;
                let mut lines = BufReader::new(output).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    for e in service.read(&l) {
                        failed |= matches!(e, Event::Failed { .. } | Event::Lost);
                        let _ = tx.send(e);
                    }
                }
                failed
            };
            let (_, _, failed) = tokio::join!(write, complain, read);
            let ended = child.wait().await;
            if !failed && !ended.is_ok_and(|s| s.success()) {
                let why = said.trim().lines().last().unwrap_or("it stopped without saying why");
                let _ = tx.send(Event::Failed { message: format!("{}: {why}", service.name()) });
            }
        });
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let run = Run { events: Arc::new(tokio::sync::Mutex::new(rx)), task: task.abort_handle() };
        self.open.lock().unwrap().insert(id, run);
        Ok(id)
    }

    /// Waits for more of an answer. Nothing more means that it is finished.
    pub async fn next(&self, id: u32) -> Vec<Event> {
        let Some(events) = self.open.lock().unwrap().get(&id).map(|r| r.events.clone()) else { return vec![] };
        let mut out = vec![];
        let mut events = events.lock().await;
        if events.recv_many(&mut out, 200).await == 0 {
            self.open.lock().unwrap().remove(&id);
        }
        out
    }

    pub fn stop(&self, id: u32) {
        if let Some(r) = self.open.lock().unwrap().remove(&id) {
            r.task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_claude_code_prints() {
        let read = |l: &str| ClaudeCode.read(l);
        assert_eq!(
            read(r#"{"type":"system","subtype":"init","session_id":"ab-1"}"#),
            [Event::Session { id: "ab-1".into() }]
        );
        assert_eq!(
            read(r#"{"type":"stream_event","event":{"delta":{"type":"text_delta","text":"Hi"}}}"#),
            [Event::Text { text: "Hi".into() }]
        );
        assert_eq!(
            read(r#"{"type":"result","is_error":true,"result":"Not logged in"}"#),
            [Event::Failed { message: "Not logged in".into() }]
        );
        // As version 2.1.229 says it.
        let gone = r#"{"type":"result","subtype":"error_during_execution","is_error":true,"session_id":"0","errors":["No conversation found with session ID: 0"]}"#;
        assert_eq!(read(gone), [Event::Lost]);
        assert!(read(r#"{"type":"result","is_error":false,"result":"Hi"}"#).is_empty());
        assert!(read("not json").is_empty());
    }

    #[test]
    fn a_service_gets_no_tools_and_only_known_choices() {
        let ask = Ask { model: "opus".into(), effort: "".into(), session: Some("ab-1".into()) };
        let args = ClaudeCode.arguments(&ask, Path::new("i.md"));
        assert!(args.contains(&"--tools=".to_string()) && args.contains(&"--strict-mcp-config".to_string()));
        assert!(args.contains(&"--model=opus".to_string()) && args.contains(&"--resume=ab-1".to_string()));
        assert!(!args.iter().any(|a| a.starts_with("--effort")));
        let runs = Runs::default();
        let start = |model: &str, session: &str| {
            let ask = Ask { model: model.into(), effort: "".into(), session: Some(session.into()) };
            tauri::async_runtime::block_on(runs.start("claude", ask, "", "".into(), Path::new("nowhere")))
        };
        assert!(start("--dangerously", "ab").is_err());
        assert!(start("opus", "x --y").is_err());
    }

    /// Talks to the real thing: `cargo test -p graphlo -- --ignored`.
    #[test]
    #[ignore = "needs Claude Code, signed in"]
    fn claude_code_answers() {
        tauri::async_runtime::block_on(async {
            let runs = Runs::default();
            let folder = std::env::temp_dir().join("graphlo-test");
            let ask = Ask { model: "haiku".into(), effort: "low".into(), session: None };
            let id = runs.start("claude", ask, "Be terse.", "Say plum.".into(), &folder).await.unwrap();
            let mut all = vec![];
            loop {
                let some = runs.next(id).await;
                if some.is_empty() {
                    break;
                }
                all.extend(some);
            }
            let text: String =
                all.iter().filter_map(|e| if let Event::Text { text } = e { Some(text.as_str()) } else { None }).collect();
            assert!(text.to_lowercase().contains("plum"), "{all:?}");
            assert!(matches!(all[0], Event::Session { .. }));
        });
    }
}
