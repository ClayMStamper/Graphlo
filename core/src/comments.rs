//! Comments, as `documents.get` returns them when asked to include them.

use crate::doc::Doc;
use crate::sync::cell_at;
use crate::tree::Page;
use serde_json::{json, Value};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comment {
    pub id: String,
    /// The text it is about, as it was when the comment was made.
    pub quote: String,
    pub resolved: bool,
    /// Where that text is now, unless it has been deleted.
    pub place: Option<Place>,
    /// The comment itself, then the replies.
    pub posts: Vec<Post>,
}

/// Cells of a tab, as the server has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub tab: String,
    pub from: usize,
    pub to: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Post {
    pub id: String,
    pub author: String,
    /// Written by whoever is signed in. Google lets nobody else change it.
    pub mine: bool,
    pub text: String,
    /// RFC 3339.
    pub time: String,
    pub action: Option<Action>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Resolve,
    Reopen,
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

/// Comments in the order of the text they are about; those that lost their
/// place come last.
pub fn parse(book: &Value, tabs: &[(Page, Doc)]) -> Vec<Comment> {
    let mut anchors = vec![];
    find_anchors(&book["tabs"], tabs, &mut anchors);
    let mut out: Vec<(usize, Comment)> = list(&book["comments"])
        .iter()
        .filter(|t| t["headPost"]["deleted"] != json!(true))
        .map(|t| {
            let anchor = t["anchorId"].as_str().filter(|a| !a.is_empty());
            let at = anchors.iter().position(|(id, _)| Some(id.as_str()) == anchor);
            let posts = std::iter::once(&t["headPost"]).chain(list(&t["replies"]));
            let c = Comment {
                id: text(&t["commentId"]),
                quote: text(&t["plainTextQuote"]),
                resolved: t["status"] == "RESOLVED",
                place: at.map(|i| anchors[i].1.clone()),
                posts: posts.filter(|p| p["deleted"] != json!(true)).map(post).collect(),
            };
            (at.unwrap_or(usize::MAX), c)
        })
        .collect();
    out.sort_by_key(|(at, _)| *at);
    out.into_iter().map(|(_, c)| c).collect()
}

/// Every anchor with its place, in reading order.
fn find_anchors(json: &Value, tabs: &[(Page, Doc)], out: &mut Vec<(String, Place)>) {
    for t in list(json) {
        let id = text(&t["tabProperties"]["tabId"]);
        if let Some((_, doc)) = tabs.iter().find(|(p, _)| p.id == id) {
            let anchors = &t["documentTab"]["commentAnchors"];
            let all: Vec<&Value> = match anchors {
                Value::Object(o) => o.values().collect(),
                other => list(other).iter().collect(),
            };
            let mut here: Vec<(String, Place)> = all
                .into_iter()
                .filter_map(|a| {
                    // Headers and footnotes have a segment, and no place here.
                    let r = list(&a["ranges"]).iter().find(|r| text(&r["segmentId"]).is_empty())?;
                    let n = |k: &str| r[k].as_u64().map(|n| n as u32);
                    let (from, to) = (cell_at(doc, n("startIndex")?), cell_at(doc, n("endIndex")?));
                    (from < to).then(|| (text(&a["anchorId"]), Place { tab: id.clone(), from, to }))
                })
                .collect();
            here.sort_by_key(|(_, p)| (p.from, p.to));
            out.append(&mut here);
        }
        find_anchors(&t["childTabs"], tabs, out);
    }
}

fn post(p: &Value) -> Post {
    let name = text(&p["author"]["displayName"]);
    Post {
        id: text(&p["postId"]),
        author: if name.is_empty() { "Someone".into() } else { name },
        mine: p["author"]["me"] == json!(true),
        text: text(&p["content"]),
        time: text(&p["createTime"]),
        action: match p["commentAction"].as_str() {
            Some("RESOLVE") => Some(Action::Resolve),
            Some("REOPEN") => Some(Action::Reopen),
            _ => None,
        },
    }
}

/// `from` and `to` are positions in Google Docs, not cells.
pub fn insert(tab: &str, from: u32, to: u32, words: &str) -> Value {
    json!({ "insertComment": {
        "content": words,
        "range": { "startIndex": from, "endIndex": to, "tabId": tab },
    }})
}
pub fn reply(comment: &str, words: &str) -> Value {
    json!({ "addCommentReply": { "commentId": comment, "post": { "content": words } } })
}
pub fn act(comment: &str, action: Action) -> Value {
    let name = match action {
        Action::Resolve => "RESOLVE",
        Action::Reopen => "REOPEN",
    };
    json!({ "addCommentReply": { "commentId": comment, "post": { "commentAction": name } } })
}
/// `post` is `None` for the whole thread.
pub fn delete(comment: &str, post: Option<&str>) -> Value {
    match post {
        None => json!({ "deleteComment": { "commentId": comment } }),
        Some(p) => json!({ "deleteCommentReply": { "commentId": comment, "postId": p } }),
    }
}
