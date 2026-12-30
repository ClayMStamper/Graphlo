//! Chats, the way they are kept in files.
//!
//! Files written by any version have to open in every later one, and must not
//! lose anything when an older one saves them. So:
//! - only ever add fields, each with a default, and never change what one means;
//! - fields that this version does not know are kept and written back;
//! - if a change really cannot be made that way, raise `FORMAT` and turn the old
//!   form into the new one in `upgrade`. A file with a higher number than ours
//!   can be read, but is never written;
//! - `core/tests/chats` has a file from each format, and those stay.

use crate::assist::{self, Part};
use crate::doc::Doc;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};

pub const FORMAT: u32 = 1;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Thread {
    pub format: u32,
    pub id: String,
    /// The Google Doc it is about.
    pub book: String,
    pub title: String,
    pub service: String,
    pub model: String,
    pub effort: String,
    /// What the service calls this conversation. It may have forgotten it.
    pub session: Option<String>,
    /// Milliseconds since 1970.
    pub created: f64,
    pub updated: f64,
    #[serde(skip)]
    pub turns: Vec<Turn>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Turn {
    pub mine: bool,
    pub text: String,
    /// What was selected when it was asked.
    pub about: Option<String>,
    pub failed: Option<String>,
    /// What became of the edits, by their place among the parts.
    pub fates: BTreeMap<usize, Fate>,
    /// The pages as they were sent, as far as there are edits to them. That is
    /// what line numbers are about.
    #[serde(skip)]
    pub seen: HashMap<String, Doc>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// `state` is one of the constants, or something from a later version.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fate {
    pub state: String,
    pub why: String,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Fate {
    pub const ACCEPTED: &str = "accepted";
    pub const DISMISSED: &str = "dismissed";
    pub const REFUSED: &str = "refused";

    pub fn new(state: &str, why: &str) -> Fate {
        Fate { state: state.into(), why: why.into(), rest: Map::new() }
    }
    pub fn is(&self, state: &str) -> bool {
        self.state == state
    }
}

const UNREADABLE: &str = "(This message is from a newer version of Graphlo.)";
/// The fields of a turn that could not be read are kept under this name.
const RAW: &str = "graphlo-raw";

/// Brings a file from an earlier format up to this one.
fn upgrade(v: Value) -> Value {
    // There has only been one so far.
    v
}

pub fn read(text: &str) -> Result<Thread, String> {
    let mut v = upgrade(serde_json::from_str(text).map_err(|e| e.to_string())?);
    let fields = v.as_object_mut().ok_or("not a chat")?;
    let turns = fields.remove("turns");
    let pages = fields.remove("pages").unwrap_or_default();
    let mut thread: Thread = serde_json::from_value(v).map_err(|e| e.to_string())?;
    let Some(Value::Array(turns)) = turns else { return Err("not a chat".into()) };
    thread.turns = turns
        .into_iter()
        .map(|mut t| {
            let raw = t.clone();
            let seen = t.as_object_mut().and_then(|t| t.remove("seen"));
            let Ok(mut turn) = serde_json::from_value::<Turn>(t) else {
                return Turn { text: UNREADABLE.into(), rest: Map::from_iter([(RAW.into(), raw)]), ..Default::default() };
            };
            for (page, name) in seen.as_ref().and_then(Value::as_object).into_iter().flatten() {
                // Without the page its edits can only be asked for again.
                let doc = name.as_str().and_then(|n| pages.get(n)).and_then(|d| Doc::deserialize(d).ok());
                turn.seen.extend(doc.map(|d| (page.clone(), d)));
            }
            turn
        })
        .collect();
    Ok(thread)
}

impl Thread {
    /// Whether this version may save it.
    pub fn can_write(&self) -> bool {
        self.format <= FORMAT
    }

    pub fn write(&self) -> Result<String, String> {
        let mut v = serde_json::to_value(Thread { format: FORMAT, ..self.clone() }).map_err(|e| e.to_string())?;
        // Pages are long, and most are the same from one turn to the next.
        let mut pages: Vec<Value> = vec![];
        let mut turns = vec![];
        for t in &self.turns {
            if let Some(raw) = t.rest.get(RAW) {
                turns.push(raw.clone());
                continue;
            }
            let mut out = serde_json::to_value(t).map_err(|e| e.to_string())?;
            let mut seen = Map::new();
            for page in t.edited_pages() {
                let Some(doc) = t.seen.get(&page) else { continue };
                let doc = serde_json::to_value(doc).map_err(|e| e.to_string())?;
                let at = pages.iter().position(|p| *p == doc).unwrap_or_else(|| {
                    pages.push(doc);
                    pages.len() - 1
                });
                seen.insert(page, at.to_string().into());
            }
            if !seen.is_empty() {
                out["seen"] = seen.into();
            }
            turns.push(out);
        }
        v["turns"] = turns.into();
        v["pages"] = pages.into_iter().enumerate().map(|(i, p)| (i.to_string(), p)).collect::<Map<_, _>>().into();
        serde_json::to_string(&v).map_err(|e| e.to_string())
    }

    /// The conversation so far, for a service that has forgotten it.
    pub fn transcript(&self) -> String {
        const MOST: usize = 60_000;
        let mut parts: Vec<String> = vec![];
        let mut size = 0;
        for t in self.turns.iter().rev().filter(|t| !t.text.is_empty()) {
            let who = if t.mine { "user" } else { "you" };
            let part = format!("<{who}>\n{}\n</{who}>", t.text);
            size += part.len();
            if size > MOST {
                break;
            }
            parts.push(part);
        }
        parts.reverse();
        format!("<conversation-so-far>\n{}\n</conversation-so-far>\n\n", parts.join("\n"))
    }
}

impl Turn {
    fn edited_pages(&self) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        if !self.mine {
            for p in assist::parts(&self.text) {
                if let Part::Edit(Ok(e)) = p {
                    if !out.iter().any(|p| p == e.page()) {
                        out.push(e.page().to_string());
                    }
                }
            }
        }
        out
    }
}

/// The first words of the first question.
pub fn title(question: &str) -> String {
    let words = question.split_whitespace().collect::<Vec<_>>().join(" ");
    if words.chars().count() <= 60 {
        return words;
    }
    let short: String = words.chars().take(59).collect();
    let end = short.rfind(' ').filter(|&i| i > 30).unwrap_or(short.len());
    short[..end].to_string() + "…"
}
