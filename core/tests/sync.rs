//! Runs planned requests against a stand-in for the Docs server that enforces
//! the documented rules, and checks that the document ends up as asked.

use graphlo_core::doc::*;
use graphlo_core::sync::{renamed, without_images, Req, BODY_START};
use std::collections::HashSet;
use std::ops::Range;

fn plan(base: &Doc, target: &Doc) -> Vec<Req> {
    graphlo_core::sync::plan(base, target, &HashSet::new())
}

/// Docs does not document whose style survives when two paragraphs merge.
#[derive(Clone, Copy, PartialEq)]
enum Survivor {
    First,
    Last,
}

struct Server {
    cells: Vec<Cell>,
    survivor: Survivor,
    /// Images that may be deleted without having been inserted elsewhere.
    gone: HashSet<String>,
}

impl Server {
    fn new(doc: &Doc, survivor: Survivor) -> Self {
        Server { cells: doc.cells(), survivor, gone: HashSet::new() }
    }
    fn index(&self, at: u32) -> usize {
        let mut pos = BODY_START;
        for (i, c) in self.cells.iter().enumerate() {
            if pos == at {
                return i;
            }
            pos += c.len16();
            assert!(pos <= at, "index {at} is inside {c:?}");
        }
        assert_eq!(pos, at, "index past the end");
        self.cells.len()
    }
    fn cells_in(&self, r: &Range<u32>) -> Range<usize> {
        assert!(r.start < r.end, "empty range");
        self.index(r.start)..self.index(r.end)
    }
    fn para_end(&self, i: usize) -> usize {
        i + self.cells[i..].iter().position(Cell::is_nl).expect("text outside a paragraph")
    }
    fn para_ends(&self, r: &Range<u32>) -> Vec<usize> {
        let r = self.cells_in(r);
        let mut out: Vec<usize> = r.clone().filter(|&i| self.cells[i].is_nl()).collect();
        if !self.cells[r.end - 1].is_nl() {
            out.push(self.para_end(r.end - 1));
        }
        out
    }
    fn run(&mut self, reqs: &[Req]) {
        for r in reqs {
            self.apply(r);
        }
    }
    fn apply(&mut self, req: &Req) {
        match req {
            Req::Delete(r) => {
                let r = self.cells_in(r);
                for i in r.clone() {
                    let c = &self.cells[i];
                    let copied = c.can_move() && self.cells.iter().filter(|x| *x == c).count() == 2;
                    let meant = matches!(c, Cell::Atom(a) if self.gone.contains(&a.key));
                    assert!(!c.is_protected() || copied || meant, "deleted {c:?}");
                }
                if self.cells[r.end - 1].is_nl() {
                    let next = self.cells.get(r.end).expect("deleted the last newline");
                    assert!(!next.is_opaque(), "deleted the newline before a table");
                }
                let first = r.clone().find(|&i| self.cells[i].is_nl()).map(|i| self.cells[i].clone());
                let whole = r.start == 0 || self.cells[r.start - 1].is_nl() || self.cells[r.start - 1].is_opaque();
                self.cells.drain(r.clone());
                if let (Some(first), Survivor::First, false) = (first, self.survivor, whole) {
                    let end = self.para_end(r.start);
                    self.cells[end] = first;
                }
            }
            Req::Insert { at, text } => {
                let i = self.index(*at);
                let here = self.cells.get(i).expect("inserted after the last newline");
                assert!(!here.is_opaque(), "inserted at the start of a table");
                let style = [i.checked_sub(1), Some(i)]
                    .into_iter()
                    .flatten()
                    .find_map(|j| match &self.cells[j] {
                        Cell::Ch(_, s) => Some(s.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                let nl = self.cells[self.para_end(i)].clone();
                let new = text.chars().map(|c| if c == '\n' { nl.clone() } else { Cell::Ch(c, style.clone()) });
                self.cells.splice(i..i, new.collect::<Vec<_>>());
            }
            Req::Image { at, key, uri, size } => {
                let i = self.index(*at);
                assert!(!self.cells.get(i).expect("an image after the last newline").is_opaque());
                self.cells.insert(i, image(key, uri, *size));
            }
            Req::ParaKind(r, k) => {
                for i in self.para_ends(r) {
                    if let Cell::Nl(s) = &mut self.cells[i] {
                        s.kind = *k;
                        // Docs does not say whether this survives.
                        if self.survivor == Survivor::Last {
                            s.align = Align::Start;
                        }
                    }
                }
            }
            Req::ParaAlign(r, a) => {
                for i in self.para_ends(r) {
                    if let Cell::Nl(s) = &mut self.cells[i] {
                        s.align = *a;
                    }
                }
            }
            Req::TextStyle(r, s, m) => {
                for i in self.cells_in(r) {
                    if let Cell::Ch(_, c) = &mut self.cells[i] {
                        if m.link {
                            c.link = s.link.clone();
                        }
                        if m.script {
                            c.script = s.script;
                        }
                        for (on, to, from) in [
                            (m.bold, &mut c.bold, s.bold),
                            (m.italic, &mut c.italic, s.italic),
                            (m.underline, &mut c.underline, s.underline),
                            (m.strike, &mut c.strike, s.strike),
                            (m.code, &mut c.code, s.code),
                            (m.caps, &mut c.caps, s.caps),
                        ] {
                            if on {
                                *to = from;
                            }
                        }
                        *c = c.clone().normalized();
                    }
                }
            }
            Req::DeleteBullets(r) => {
                for i in self.para_ends(r) {
                    if let Cell::Nl(s) = &mut self.cells[i] {
                        s.list = None;
                    }
                }
            }
            Req::ResetIndent(r) => {
                self.para_ends(r);
            }
            Req::CreateBullets(r, k) => {
                for end in self.para_ends(r).into_iter().rev() {
                    let start = self.cells[..end]
                        .iter()
                        .rposition(|c| c.is_nl() || c.is_opaque())
                        .map_or(0, |i| i + 1);
                    let tabs = self.cells[start..end]
                        .iter()
                        .take_while(|c| matches!(c, Cell::Ch('\t', _)))
                        .count();
                    if let Cell::Nl(s) = &mut self.cells[end] {
                        s.list = Some((*k, tabs as u8));
                    }
                    self.cells.drain(start..start + tabs);
                }
            }
        }
    }
}

fn image(key: &str, uri: &str, size: (f64, f64)) -> Cell {
    Cell::Atom(Atom { key: key.into(), label: "Image".into(), len: 1, image: Some(uri.into()), size: Some(size), ..Default::default() })
}

fn check(base: &Doc, target: &Doc) -> Vec<Req> {
    let reqs = plan(base, target);
    for survivor in [Survivor::First, Survivor::Last] {
        let mut s = Server::new(base, survivor);
        s.run(&reqs);
        assert_eq!(&Doc::from_cells(s.cells), target, "\nfrom {base:#?}\nrequests {reqs:#?}");
    }
    reqs
}

fn p(text: &str) -> Block {
    Block::Para(Para::text(ParaStyle::default(), text))
}
fn styled(kind: ParaKind, list: Option<(ListKind, u8)>, text: &str) -> Block {
    Block::Para(Para::text(ParaStyle { kind, list, ..Default::default() }, text))
}
fn li(level: u8, text: &str) -> Block {
    styled(ParaKind::Normal, Some((ListKind::Bullet, level)), text)
}
fn table(key: &str) -> Block {
    Block::Opaque(Opaque { key: key.into(), label: "Table".into(), len: 9, rows: vec![], links: vec![], images: vec![] })
}
fn doc(blocks: Vec<Block>) -> Doc {
    Doc { blocks }
}

#[test]
fn no_change_sends_nothing() {
    let d = doc(vec![p("hello"), table("t"), p("")]);
    assert!(plan(&d, &d).is_empty());
}

#[test]
fn typing_only_inserts_the_new_letters() {
    let reqs = check(&doc(vec![p("Hello world")]), &doc(vec![p("Hello big world")]));
    let texts: Vec<_> =
        reqs.iter().filter_map(|r| if let Req::Insert { at, text } = r { Some((*at, text.trim())) } else { None }).collect();
    assert_eq!(texts, [(7, "big")]);
    assert!(!reqs.iter().any(|r| matches!(r, Req::Delete(_))));
}

#[test]
fn indexes_count_utf16_units() {
    check(&doc(vec![p("a🦀b"), p("é漢")]), &doc(vec![p("a🦀🦀b!"), p("漢🎉")]));
}

#[test]
fn appending_and_removing_the_last_paragraph() {
    let (one, two) = (doc(vec![p("a")]), doc(vec![p("a"), p("b")]));
    check(&one, &two);
    check(&two, &one);
}

#[test]
fn paragraphs_next_to_a_table() {
    check(&doc(vec![p("a"), table("t"), p("z")]), &doc(vec![p("a"), p("b"), table("t"), p("z")]));
    check(&doc(vec![p("a"), p("b"), table("t"), p("z")]), &doc(vec![p("a"), table("t"), p("z")]));
    check(&doc(vec![p("a"), table("t"), p("z")]), &doc(vec![p("a"), table("t"), p("y"), p("z")]));
}

#[test]
fn a_removed_table_is_kept() {
    for target in [doc(vec![p("a"), p("z")]), doc(vec![p("az")]), doc(vec![p("aXz")]), doc(vec![p("")])] {
        let base = doc(vec![p("a"), table("t"), p("z")]);
        let mut s = Server::new(&base, Survivor::First);
        s.run(&plan(&base, &target));
        assert!(s.cells.iter().any(Cell::is_opaque));
    }
}

#[test]
fn a_pasted_table_is_left_out() {
    let base = doc(vec![p("a")]);
    let mut s = Server::new(&base, Survivor::First);
    s.run(&plan(&base, &doc(vec![p("a"), table("t"), p("b")])));
    assert_eq!(Doc::from_cells(s.cells), doc(vec![p("a"), p("b")]));
}

#[test]
fn enter_after_a_heading() {
    let h = styled(ParaKind::Heading(1), None, "Title");
    check(&doc(vec![h.clone(), p("x")]), &doc(vec![h.clone(), p("new"), p("x")]));
    check(&doc(vec![h.clone()]), &doc(vec![h, p("new")]));
}

#[test]
fn a_new_list_item_leaves_the_list_alone() {
    let reqs = check(&doc(vec![li(0, "a"), li(1, "b")]), &doc(vec![li(0, "a"), li(1, "b"), li(1, "c")]));
    assert!(!reqs.iter().any(|r| matches!(r, Req::CreateBullets(..))), "{reqs:?}");
}

#[test]
fn list_nesting() {
    check(
        &doc(vec![p("a"), p("b"), p("c"), p("end")]),
        &doc(vec![li(0, "a"), li(1, "b"), li(2, "c"), p("end")]),
    );
    check(&doc(vec![li(0, "a"), li(1, "b"), p("c")]), &doc(vec![li(0, "a"), p("b"), li(0, "c")]));
}

#[test]
fn formatting_only_touches_what_changed() {
    let mut para = Para::default();
    para.push_text("one ", Style::default());
    para.push_text("two", Style { bold: true, ..Default::default() });
    let reqs = check(&doc(vec![p("one two")]), &doc(vec![Block::Para(para)]));
    assert_eq!(reqs.len(), 1);
    assert_eq!(
        reqs[0].to_json("t.1"),
        serde_json::json!({ "updateTextStyle": {
            "range": { "startIndex": 5, "endIndex": 8, "tabId": "t.1" },
            "textStyle": { "bold": true },
            "fields": "bold",
        }})
    );
}

/// The convention for a page reference is the one Google Docs users already
/// have: a link to the other tab, showing its title.
#[test]
fn a_page_reference_is_an_ordinary_docs_link() {
    let with = |link: String| {
        let mut para = Para::text(ParaStyle::default(), "See ");
        para.push_text("Guilds", Style { link: Some(link), ..Default::default() });
        doc(vec![Block::Para(para)])
    };
    let target = with(tab_link("t.g"));
    let reqs = check(&doc(vec![p("See ")]), &target);
    assert_eq!(reqs[0].to_json("t.1"), serde_json::json!({
        "insertText": { "location": { "index": 5, "tabId": "t.1" }, "text": "Guilds" }
    }));
    let link = |d: &Doc| plan(&doc(vec![p("See ")]), d)[1].to_json("t.1")["updateTextStyle"]["textStyle"]["link"].clone();
    assert_eq!(link(&target), serde_json::json!({ "tabId": "t.g" }));
    assert_eq!(target.references("any"), ["t.g"]);
    // Links to a heading keep the tab that the heading is in.
    assert_eq!(link(&with("#heading=h.x&tab=t.g".into())), serde_json::json!({ "heading": { "id": "h.x", "tabId": "t.g" } }));
    assert_eq!(link(&with("#bookmark=b".into())), serde_json::json!({ "bookmark": { "id": "b", "tabId": "t.1" } }));
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

fn random_style(r: &mut Rng) -> Style {
    if !r.one_in(3) {
        return Style::default();
    }
    Style {
        bold: r.one_in(2),
        italic: r.one_in(3),
        underline: r.one_in(4),
        strike: r.one_in(5),
        code: r.one_in(4),
        script: [Script::None, Script::None, Script::Super, Script::Sub][r.below(4)],
        caps: r.one_in(6),
        link: r.one_in(4).then(|| doc_url(&format!("id{}", r.below(3)))),
    }
}
fn random_text(r: &mut Rng, p: &mut Para) {
    for _ in 0..r.below(4) {
        let word: String = (0..r.below(6)).map(|_| ['a', 'b', ' ', '🦀', 'é'][r.below(5)]).collect();
        let style = random_style(r);
        p.push_text(&word, style);
    }
}
fn random_para(r: &mut Rng) -> Block {
    let kinds = [ParaKind::Normal, ParaKind::Normal, ParaKind::Heading(1), ParaKind::Title];
    let lists = [ListKind::Bullet, ListKind::Number, ListKind::Check];
    let list = r.one_in(3).then(|| (lists[r.below(3)], r.below(3) as u8));
    let align = [Align::Start, Align::Start, Align::Center, Align::Justify][r.below(4)];
    let mut p = Para { style: ParaStyle { kind: kinds[r.below(4)], list, align }, inlines: vec![] };
    random_text(r, &mut p);
    if r.one_in(5) {
        let key = format!("atom{}", r.below(1 << 30));
        p.inlines.push(Inline::Atom(Atom { key, label: "Image".into(), len: 1, ..Default::default() }));
        p.push_text("!", Style::default());
    }
    Block::Para(p)
}
fn random_doc(r: &mut Rng) -> Doc {
    let mut blocks = vec![];
    for i in 0..1 + r.below(6) {
        blocks.push(random_para(r));
        if r.one_in(4) {
            blocks.push(table(&format!("t{i}")));
        }
    }
    blocks.push(random_para(r));
    Doc { blocks }
}

/// Edits everything except the objects that the editor may not remove.
fn random_edit(r: &mut Rng, d: &Doc) -> Doc {
    let mut cells = d.cells();
    for _ in 0..1 + r.below(5) {
        let i = r.below(cells.len());
        match r.below(5) {
            0 | 1 => {
                let extra = random_para(r);
                let mut new = vec![];
                extra.cells(&mut new);
                new.retain(|c| !c.is_protected());
                if r.one_in(2) {
                    new.pop();
                }
                // Text needs a paragraph to live in.
                let i = if cells[i].is_opaque() { 0 } else { i };
                cells.splice(i..i, new);
            }
            2 => {
                let mut left = r.below(8);
                let mut at = i;
                while left > 0 && at + 1 < cells.len() {
                    let walled = cells[at].is_nl() && cells[at + 1].is_opaque();
                    if cells[at].is_protected() || walled {
                        at += 1;
                    } else {
                        cells.remove(at);
                    }
                    left -= 1;
                }
            }
            3 => {
                let s = random_style(r);
                for c in cells.iter_mut().skip(i).take(5) {
                    if let Cell::Ch(_, x) = c {
                        *x = s.clone().normalized();
                    }
                }
            }
            _ => {
                if let Some(Cell::Nl(s)) = cells[i..].iter_mut().find(|c| c.is_nl()) {
                    let Block::Para(p) = random_para(r) else { unreachable!() };
                    *s = p.style;
                }
            }
        }
    }
    Doc::from_cells(cells)
}

#[test]
fn random_edits_arrive_exactly() {
    let mut r = Rng(0x9e3779b97f4a7c15);
    for _ in 0..30_000 {
        let base = random_doc(&mut r);
        let target = random_edit(&mut r, &base);
        check(&base, &target);
    }
}

#[test]
fn unrelated_documents_never_lose_protected_content() {
    let mut r = Rng(42);
    for _ in 0..10_000 {
        let (base, target) = (random_doc(&mut r), random_doc(&mut r));
        let count = |c: &[Cell]| c.iter().filter(|c| c.is_protected()).count();
        let mut s = Server::new(&base, Survivor::Last);
        s.run(&plan(&base, &target));
        assert_eq!(count(&s.cells), count(&base.cells()));
        // Whatever was left behind, a second save has nothing new to say.
        let now = Doc::from_cells(s.cells);
        assert!(plan(&now, &now).is_empty());
    }
}

/// `[x]` is an image that can move, `(x)` one that cannot, `T` a table.
fn sketch(lines: &[&str]) -> Doc {
    let mut cells = vec![];
    for l in lines {
        if *l == "T" {
            table("t").cells(&mut cells);
            continue;
        }
        let mut chars = l.chars();
        while let Some(c) = chars.next() {
            let c = match c {
                '[' | '(' => {
                    let mut key = || chars.by_ref().take_while(|c| !"])".contains(*c)).collect::<String>();
                    match c {
                        '[' => image(&key(), "https://x/i", (90.0, 60.0)),
                        _ => Cell::Atom(Atom { key: key(), label: "Image".into(), len: 1, ..Default::default() }),
                    }
                }
                c => Cell::Ch(c, Style::default()),
            };
            cells.push(c);
        }
        cells.push(Cell::Nl(ParaStyle::default()));
    }
    Doc::from_cells(cells)
}

#[test]
fn moving_an_image_leaves_the_text_alone() {
    let reqs = check(&sketch(&["one [a]two", "three"]), &sketch(&["one two", "thr[a]ee"]));
    assert_eq!(reqs, [
        Req::Image { at: 13, key: "a".into(), uri: "https://x/i".into(), size: (90.0, 60.0) },
        Req::Delete(5..6),
    ]);
    assert_eq!(reqs[0].to_json("t.1"), serde_json::json!({ "insertInlineImage": {
        "location": { "index": 13, "tabId": "t.1" },
        "uri": "https://x/i",
        "objectSize": { "width": { "magnitude": 90.0, "unit": "PT" }, "height": { "magnitude": 60.0, "unit": "PT" } },
    }}));
    let texts = |r: &[Req]| r.iter().any(|r| matches!(r, Req::Insert { text, .. } if text != "\n"));
    for (from, to) in [
        (vec!["a", "b", "[x]", "c"], vec!["a", "[x]", "b", "c"]),
        (vec!["[x]", "a", "b"], vec!["a", "b", "[x]"]),
        (vec!["a[x]", "b"], vec!["a", "b", "[x]"]),
        (vec!["a", "T", "[x]b"], vec!["a[x]", "T", "b"]),
        (vec!["a", "T", "[x]", "b"], vec!["a", "[x]", "T", "b"]),
        (vec!["a [x] b (y) c"], vec!["a  b (y) c[x]"]),
        (vec!["[x][y][z]"], vec!["[z][x][y]"]),
        (vec!["[x]", "(y)"], vec!["(y)", "[x]"]),
    ] {
        assert!(!texts(&check(&sketch(&from), &sketch(&to))), "{from:?} {to:?}");
    }
    check(&sketch(&["see [x] here"]), &sketch(&["see that here", "and [x]", "there"]));
}

#[test]
fn images_only_go_when_meant() {
    let (with, without) = (sketch(&["a", "[x]", "b"]), sketch(&["a", "b"]));
    let mut s = Server::new(&with, Survivor::First);
    s.run(&plan(&with, &without)); // Panics when it is deleted.
    s.gone = ["x".to_string()].into();
    let mut s = Server { cells: with.cells(), ..s };
    s.run(&graphlo_core::sync::plan(&with, &without, &s.gone.clone()));
    assert_eq!(Doc::from_cells(s.cells), without);
    // A new one is inserted.
    check(&without, &with);
    // One with alt text stays, whatever the target claims about it.
    let fixed = sketch(&["(x)a", "b"]);
    assert!(plan(&fixed, &sketch(&["a", "b[x]"])).iter().all(|r| !matches!(r, Req::Image { .. })));
}

#[test]
fn a_refused_image_goes_back() {
    let (base, target) = (sketch(&["a [x]", "b"]), sketch(&["a more", "b[x][new]"]));
    assert_eq!(without_images(&base, &target), sketch(&["a more[x]", "b"]));
    let base = sketch(&["a", "[x]", "b"]);
    assert_eq!(without_images(&base, &sketch(&["a", "b", "[x]"])), base);
    assert_eq!(without_images(&base, &sketch(&["a", "[x]", "b", "[new]"])), base);
    assert_eq!(without_images(&sketch(&["a", "b"]), &sketch(&["a!", "[new]", "b"])), sketch(&["a!", "b"]));
}

#[test]
fn a_moved_image_is_recognised_by_its_size() {
    let pairs = |a: &[&str], b: &[&str]| renamed(&sketch(a), &sketch(b));
    assert_eq!(pairs(&["[x]a"], &["a[y]"]), [("x".to_string(), "y".to_string())]);
    assert!(pairs(&["[x][z]a"], &["a[y]"]).is_empty());
    assert!(pairs(&["[x]a"], &["a[x][y]"]).is_empty());
}

#[test]
fn random_image_moves_arrive_exactly() {
    let mut r = Rng(7);
    for _ in 0..20_000 {
        let mut cells = random_doc(&mut r).cells();
        for k in 0..1 + r.below(3) {
            let i = r.below(cells.len());
            if !cells[i].is_opaque() {
                cells.insert(i, image(&format!("m{k}"), "https://x/i", (90.0, 60.0)));
            }
        }
        let base = Doc::from_cells(cells);
        let mut cells = if r.one_in(2) { random_edit(&mut r, &base) } else { base.clone() }.cells();
        for _ in 0..1 + r.below(2) {
            let Some(from) = cells.iter().position(|c| c.can_move() && r.one_in(2)) else { continue };
            let image = cells.remove(from);
            let to = r.below(cells.len());
            // Next to text, or as a line of its own.
            let line = r.one_in(2) && !cells[to].is_opaque() && (to == 0 || cells[to - 1].is_nl());
            if cells[to].is_opaque() {
                cells.insert(from, image);
            } else if line {
                cells.splice(to..to, [image, Cell::Nl(ParaStyle::default())]);
            } else {
                cells.insert(to, image);
            }
        }
        check(&base, &Doc::from_cells(cells));
    }
}
