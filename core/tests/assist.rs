//! What an AI service is shown, and what its edits do to a doc.

use graphlo_core::assist::*;
use graphlo_core::doc::*;
use graphlo_core::merge::merge;
use graphlo_core::tree::{Page, Tree};

fn doc(text: &str) -> Doc {
    read_text(text)
}
fn atom(key: &str) -> Inline {
    Inline::Atom(Atom { key: key.into(), label: "Image".into(), len: 1, ..Default::default() })
}
fn table() -> Block {
    let rows = vec![vec!["a".into(), "b".into()]];
    Block::Opaque(Opaque { key: "t".into(), label: "Table".into(), len: 9, rows, links: vec![], images: vec![] })
}
fn edit(json: &str) -> Edit {
    let answer = format!("Sure.\n{FENCE}\n{json}\n```\n");
    match &parts(&answer)[..] {
        [Part::Text(_), Part::Edit(Ok(e))] => e.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_page_reads_as_numbered_markdown() {
    let mut d = doc("# Guilds\n- **Bold** and *so* on\n  1. See [Towns](#tab=t.3)");
    if let Block::Para(p) = &mut d.blocks[1] {
        p.inlines.push(atom("i"));
    }
    d.blocks.push(table());
    assert_eq!(
        lines(&d),
        ["# Guilds", "- **Bold** and *so* on<object 1: Image>", "  1. See [Towns](#tab=t.3)", "<table: a | b>"]
    );
    let page = |id: &str, title: &str| Page { id: id.into(), title: title.into(), ..Default::default() };
    let tree = Tree::new([page("t.0", "Guilds \"x\""), page("t.1", "Long")]);
    let text = context(&tree, |id| Some(if id == "t.0" { d.clone() } else { doc(&"word ".repeat(50_000)) }), Some("t.0"));
    assert!(text.contains("<page id=\"t.0\" title=\"Guilds  x \" depth=\"0\" on-screen>\n1| # Guilds\n"));
    assert!(text.contains("title=\"Long\" depth=\"0\" text=\"left out, too long\"/>"));
}

#[test]
fn stray_marks_stay_text() {
    for s in ["2 * 3 * 4", "a ~~ b", "[not a link] (x)", "5 < 6 <b>", "snake_case", "a `", "**"] {
        assert_eq!(doc(s).plain().trim_end(), s);
    }
}

#[test]
fn a_small_change_keeps_the_formatting_around_it() {
    let d = doc("One\nHeld in **every big town**, see [Guilds](#tab=t.2)");
    let e = edit(r#"{"page":"t.1","line":2,"find":"big town","replace":"large town"}"#);
    assert_eq!(lines(&apply(&d, [&e]).unwrap())[1], "Held in **every large town**, see [Guilds](#tab=t.2)");
    assert_eq!(e.preview(&d), Preview { out: vec!["big town".into()], new: vec!["large town".into()] });
    let e = edit(r#"{"page":"t.1","line":2,"find":"Held","replace":"*Held*"}"#);
    assert_eq!(lines(&apply(&d, [&e]).unwrap())[1], "*Held* in **every big town**, see [Guilds](#tab=t.2)");
    let e = edit(r#"{"page":"t.1","line":2,"find":", see [Guilds](#tab=t.2)","replace":""}"#);
    assert_eq!(lines(&apply(&d, [&e]).unwrap())[1], "Held in **every big town**");
}

#[test]
fn unclear_edits_are_refused() {
    let mut d = doc("a a\nb");
    d.blocks.push(table());
    for json in [
        r#"{"page":"p","line":1,"find":"a","replace":"c"}"#,
        r#"{"page":"p","line":2,"find":"a","replace":"c"}"#,
        r#"{"page":"p","line":0,"find":"a","replace":"c"}"#,
        r#"{"page":"p","line":9,"find":"a","replace":"c"}"#,
        r#"{"page":"p","lines":[2,3],"text":"c"}"#,
        r#"{"page":"p","lines":[2,1],"text":"c"}"#,
        r#"{"page":"p","lines":[1,9],"text":"c"}"#,
        r#"{"page":"p","after":9,"text":"c"}"#,
    ] {
        assert!(apply(&d, [&edit(json)]).is_err(), "{json}");
    }
}

#[test]
fn edits_in_one_answer_all_count_lines_the_same_way() {
    let d = doc("one\ntwo\nthree\nfour");
    let edits = [
        edit(r#"{"page":"p","after":0,"text":"zero"}"#),
        edit(r#"{"page":"p","lines":[1,2],"text":"1\n## 2\n2b"}"#),
        edit(r#"{"page":"p","line":4,"find":"fo","replace":"FO"}"#),
        edit(r#"{"page":"p","line":4,"find":"ur","replace":"UR"}"#),
        edit(r#"{"page":"p","after":3,"text":"- 3b"}"#),
    ];
    let all = apply(&d, &edits).unwrap();
    assert_eq!(lines(&all), ["zero", "1", "## 2", "2b", "three", "- 3b", "FOUR"]);

    // Accepted one at a time, out of order, while someone else types.
    let mut now = doc("one\ntwo\nthree\nfour\nfive");
    let mut done: Vec<&Edit> = vec![];
    for i in [3, 0, 4, 2, 1] {
        let before = apply(&d, done.iter().copied()).unwrap();
        done.push(&edits[i]);
        let mut in_order: Vec<&Edit> = edits.iter().filter(|e| done.contains(e)).collect();
        now = merge(&before, &now, &apply(&d, in_order.drain(..)).unwrap());
    }
    assert_eq!(lines(&now), ["zero", "1", "## 2", "2b", "three", "- 3b", "FOUR", "five"]);
}

#[test]
fn an_edit_to_text_that_changed_since_is_noticed() {
    let (d, e) = (doc("one\ntwo"), edit(r#"{"page":"p","lines":[2,2],"text":"2"}"#));
    assert!(is_current(&d, &[], &e, &doc("zero\none!\ntwo")));
    assert!(!is_current(&d, &[], &e, &doc("one\ntwo!")));
    assert!(is_current(&d, &[], &edit(r#"{"page":"p","after":0,"text":"x"}"#), &d));
}

#[test]
fn images_survive_a_rewrite() {
    let mut d = doc("a\nb");
    if let Block::Para(p) = &mut d.blocks[0] {
        p.inlines.push(atom("i"));
    }
    let line = |json: &str| lines(&apply(&d, [&edit(json)]).unwrap()).join("|");
    assert_eq!(line(r#"{"page":"p","lines":[1,1],"text":"<object 1: Image> moved"}"#), "<object 1: Image> moved|b");
    assert_eq!(line(r#"{"page":"p","lines":[1,1],"text":"gone"}"#), "gone<object 1: Image>|b");
    assert_eq!(line(r#"{"page":"p","lines":[1,2],"text":""}"#), "<object 1: Image>");
}

#[test]
fn an_answer_can_be_read_while_it_grows() {
    let answer = format!("Hi\n{FENCE}\n{{\"page\":\"p\",\"after\":1,\"text\":\"x\"}}\n```\nDone");
    for end in (0..answer.len()).filter(|&i| answer.is_char_boundary(i)) {
        for p in parts(&answer[..end]) {
            // Half an edit is never shown as text, nor taken for a whole one.
            assert!(!matches!(&p, Part::Text(t) if t.contains("page")), "{p:?}");
            assert!(!matches!(p, Part::Edit(Err(_))));
        }
    }
    assert_eq!(parts(&answer).len(), 3);
    assert!(matches!(parts(&format!("{FENCE}\n{{\"page\": 5}}\n```"))[..], [Part::Edit(Err(_))]));
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }
}

/// Bold, italic and strike do not show on a space.
fn seen(d: &Doc) -> Vec<Cell> {
    let mut cells = d.cells();
    for c in &mut cells {
        if let Cell::Ch(c, s) = c {
            if c.is_whitespace() {
                (s.bold, s.italic, s.strike) = (false, false, false);
            }
        }
    }
    cells
}

#[test]
fn any_text_comes_back_as_it_was() {
    let mut r = Rng(0x9e3779b97f4a7c15);
    let letters = ['a', 'é', '🦀', ' ', ' ', '*', '~', '`', '[', ']', '(', ')', '<', '>', '\\', '#', '-', '1', '.', '\u{b}'];
    for _ in 0..40_000 {
        let mut p = Para::default();
        p.style.kind = [ParaKind::Normal, ParaKind::Title, ParaKind::Heading(3)][r.below(3)];
        p.style.list = [None, Some((ListKind::Check, 0)), Some((ListKind::Number, 2))][r.below(3)];
        for i in 0..r.below(4) {
            let text: String = (0..1 + r.below(6)).map(|_| letters[r.below(letters.len())]).collect();
            let mut on = |n| r.below(n) == 0;
            let style = Style {
                bold: on(3),
                italic: on(3),
                underline: on(5),
                strike: on(4),
                code: on(4),
                caps: on(6),
                script: if on(6) { Script::Sub } else { Script::None },
                link: if on(4) { Some(["#tab=t.1", "https://x.y/a_(b)"][i % 2].into()) } else { None },
            };
            p.push_text(&text, style);
            if r.below(5) == 0 {
                p.inlines.push(atom(&format!("k{i}")));
            }
        }
        let before = Doc { blocks: vec![Block::Para(p)] };
        let line = lines(&before).remove(0);
        let e = Edit::Lines { page: String::new(), lines: (1, 1), text: line.clone() };
        assert_eq!(seen(&apply(&before, [&e]).unwrap()), seen(&before), "{line}");
    }
}

#[test]
fn accepting_keeps_what_was_typed_meanwhile() {
    let seen = doc("one\ntwo\nthree");
    let a = edit(r#"{"page":"p","line":2,"find":"t","replace":"T"}"#);
    let b = edit(r#"{"page":"p","line":2,"find":"wo","replace":"WO"}"#);
    let now = accept(&seen, &[], &a, &doc("one more\ntwo\nthree")).unwrap();
    let now = accept(&seen, &[&a], &b, &now).unwrap();
    assert_eq!(lines(&now), ["one more", "TWO", "three"]);
    assert!(accept(&seen, &[], &a, &doc("one\ntwo!\nthree")).is_err());
    // What was accepted before is not someone else's change, but this is.
    let c = edit(r#"{"page":"p","after":2,"text":"new"}"#);
    let after = accept(&seen, &[&a, &b], &c, &now).unwrap();
    assert_eq!(lines(&after), ["one more", "TWO", "new", "three"]);
    assert!(accept(&seen, &[&a], &b, &doc("one\nTwo!\nthree")).is_err());
    assert_eq!([0, 3, 4, 99].map(|c| line_at(&seen, c)), [1, 1, 2, 3]);
}
