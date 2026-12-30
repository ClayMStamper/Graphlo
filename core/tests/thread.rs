use graphlo_core::assist::read_text;
use graphlo_core::thread::*;
use serde_json::{json, Value};

/// A chat as version 0.3 saves it. This file is not to be changed: people have
/// ones like it. When the format changes, add another next to it.
const V1: &str = include_str!("chats/v1.json");

/// Whether all of `part` is in `whole`. Later versions may add to it.
fn has(whole: &Value, part: &Value) -> bool {
    match (whole, part) {
        (Value::Object(w), Value::Object(p)) => p.iter().all(|(k, p)| w.get(k).is_some_and(|w| has(w, p))),
        (Value::Array(w), Value::Array(p)) => w.len() == p.len() && w.iter().zip(p).all(|(w, p)| has(w, p)),
        _ => whole == part,
    }
}

#[test]
fn a_chat_from_0_3_still_opens() {
    let t = read(V1).unwrap();
    assert_eq!((t.id.as_str(), t.book.as_str(), t.title.as_str()), ("k1-ab", "gdoc1", "Make it a city"));
    assert_eq!(t.session.as_deref(), Some("ab-1"));
    assert_eq!((t.turns.len(), t.turns[0].mine, t.turns[0].about.as_deref()), (2, true, Some("town")));
    let answer = &t.turns[1];
    assert!(answer.fates[&1].is(Fate::ACCEPTED) && answer.fates[&2].is(Fate::REFUSED));
    assert_eq!(answer.seen["t.1"], read_text("Held in a town"));
    assert!(t.can_write());
    // And nothing is lost when it is saved again.
    let same: Value = serde_json::from_str(&t.write().unwrap()).unwrap();
    assert!(has(&same, &serde_json::from_str(V1).unwrap()), "{same}");
}

#[test]
fn what_later_versions_add_is_kept() {
    let mut v: Value = serde_json::from_str(V1).unwrap();
    v["pinned"] = json!(true);
    v["turns"][0]["images"] = json!(["a.png"]);
    v["turns"][1]["fates"]["1"]["by"] = json!("someone");
    v["turns"][1]["fates"]["2"] = json!({ "state": "postponed", "why": "" });
    v["turns"].as_array_mut().unwrap().push(json!({ "text": { "rich": [1, 2] } }));
    let t = read(&v.to_string()).unwrap();
    assert_eq!(t.turns.len(), 3);
    assert!(t.turns[2].text.contains("newer version"));
    let again: Value = serde_json::from_str(&t.write().unwrap()).unwrap();
    assert!(has(&again, &v), "{again}");
}

#[test]
fn a_later_format_is_read_but_never_written() {
    let mut v: Value = serde_json::from_str(V1).unwrap();
    v["format"] = json!(FORMAT + 1);
    let t = read(&v.to_string()).unwrap();
    assert!(!t.can_write() && t.turns.len() == 2);
}

#[test]
fn fields_may_be_missing_but_it_has_to_be_a_chat() {
    let t = read(r#"{"id":"x","turns":[{"text":"hi"},{}],"pages":{"0":{"odd":1}}}"#).unwrap();
    assert_eq!((t.turns[0].text.as_str(), t.turns.len()), ("hi", 2));
    for bad in ["", "[]", "{}", r#"{"turns":3}"#, "{\"turns\":["] {
        assert!(read(bad).is_err(), "{bad}");
    }
}

#[test]
fn only_pages_with_edits_are_kept_and_only_once() {
    let edit = "```graphlo\n{\"page\":\"a\",\"line\":1,\"find\":\"x\",\"replace\":\"y\"}\n```\n";
    let seen = || [("a".to_string(), read_text("x")), ("b".to_string(), read_text("long"))].into();
    let turn = |text: &str| Turn { text: text.into(), seen: seen(), ..Default::default() };
    let t = Thread { turns: vec![turn(edit), turn(edit), turn("no edits")], ..Default::default() };
    let v: Value = serde_json::from_str(&t.write().unwrap()).unwrap();
    assert_eq!(v["pages"].as_object().unwrap().len(), 1);
    let t = read(&v.to_string()).unwrap();
    assert!(t.turns[1].seen.contains_key("a") && !t.turns[1].seen.contains_key("b") && t.turns[2].seen.is_empty());
}

#[test]
fn a_transcript_keeps_the_end() {
    let turn = |mine, text: String| Turn { mine, text, ..Default::default() };
    let long = Thread { turns: vec![turn(true, "old".repeat(30_000)), turn(false, "new".into())], ..Default::default() };
    let text = long.transcript();
    assert!(text.contains("<you>\nnew\n</you>") && !text.contains("old"));
}

#[test]
fn titles_are_short() {
    assert_eq!(title("  Fix\nthe  typo "), "Fix the typo");
    let long = title(&"many words in a row ".repeat(9));
    assert!(long.chars().count() <= 60 && long.ends_with('…'), "{long}");
}
