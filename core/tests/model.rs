use graphlo_core::doc::*;
use graphlo_core::gdoc;
use graphlo_core::graph::Graph;
use graphlo_core::merge::merge;
use graphlo_core::sync::follow;
use graphlo_core::tree::*;
use serde_json::json;

fn text_doc(lines: &[&str]) -> Doc {
    Doc { blocks: lines.iter().map(|l| Block::Para(Para::text(ParaStyle::default(), l))).collect() }
}

#[test]
fn reads_a_google_doc() {
    let doc = gdoc::parse_tab(&json!({
        "lists": { "L": { "listProperties": { "nestingLevels": [
            { "glyphSymbol": "●" }, { "glyphType": "DECIMAL" }, { "glyphType": "GLYPH_TYPE_UNSPECIFIED" }
        ]}}},
        "body": { "content": [
            { "endIndex": 1, "sectionBreak": {} },
            { "startIndex": 1, "endIndex": 7, "paragraph": {
                "paragraphStyle": { "namedStyleType": "HEADING_2" },
                "elements": [
                    { "startIndex": 1, "endIndex": 3, "textRun": { "content": "Hi", "textStyle": { "bold": true } } },
                    { "startIndex": 3, "endIndex": 4, "richLink": { "richLinkProperties": {
                        "title": "Plan", "uri": "https://docs.google.com/document/d/me/edit?tab=t.chip" } } },
                    { "startIndex": 4, "endIndex": 7, "textRun": { "content": "🦀\n", "textStyle": {} } }
                ] } },
            { "startIndex": 7, "endIndex": 9, "paragraph": {
                "bullet": { "listId": "L", "nestingLevel": 1 },
                "elements": [{ "startIndex": 7, "endIndex": 9, "textRun": { "content": "a\n" } }] } },
            { "startIndex": 9, "endIndex": 20, "table": { "tableRows": [{ "tableCells": [
                { "content": [{ "paragraph": { "elements": [{ "textRun": { "content": "cell\n",
                    "textStyle": { "link": { "tabId": "t.cell" } } } }] } }] }
            ] }] } },
            { "startIndex": 20, "endIndex": 21, "paragraph": {
                "elements": [{ "startIndex": 20, "endIndex": 21, "textRun": { "content": "\n" } }] } }
        ]}
    }));
    let b = &doc.blocks;
    assert_eq!(b.len(), 4);
    let Block::Para(h) = &b[0] else { panic!() };
    assert_eq!(h.style.kind, ParaKind::Heading(2));
    assert_eq!(h.plain(), "HiPlan🦀");
    let Block::Para(l) = &b[1] else { panic!() };
    assert_eq!(l.style.list, Some((ListKind::Number, 1)));
    let Block::Opaque(t) = &b[2] else { panic!() };
    assert_eq!((t.rows[0][0].as_str(), t.len), ("cell", 11));
    // Lengths have to add up to the server's own indexes.
    assert_eq!(1 + doc.cells().iter().map(Cell::len16).sum::<u32>(), 21);
    assert_eq!(doc.references("me"), ["t.chip", "t.cell"]);
}

#[test]
fn tabs_become_pages_with_the_same_hierarchy() {
    let tab = |id: &str, title: &str, text: &str, kids: serde_json::Value| {
        let end = 2 + text.len();
        json!({
            "tabProperties": { "tabId": id, "title": title },
            "documentTab": { "body": { "content": [
                { "endIndex": 1, "sectionBreak": {} },
                { "startIndex": 1, "endIndex": end, "paragraph": { "elements": [
                    { "startIndex": 1, "endIndex": end, "textRun": { "content": format!("{text}\n") } }] } }
            ] } },
            "childTabs": kids,
        })
    };
    let mut json = json!({ "documentId": "D", "title": "Pattern Language", "revisionId": "r1", "tabs": [
        tab("t.0", "Patterns", "all", json!([
            tab("t.2", "Events", "e", json!([])),
            tab("t.1", "Guilds", "g", json!([tab("t.3", "Ranks", "r", json!([]))])),
        ])),
        tab("t.4", "Deprecated", "old", json!([])),
    ]});
    json["tabs"][1]["tabProperties"]["iconEmoji"] = json!("🗑");
    let book = gdoc::parse_book(&json);
    assert_eq!((book.title.as_str(), book.revision.as_deref()), ("Pattern Language", Some("r1")));
    assert_eq!(book.tabs[3].1.plain(), "r\n");
    let t = Tree::new(book.tabs.into_iter().map(|t| t.0));
    let names: Vec<_> = t.walk().into_iter().map(|(id, d)| (t.get(&id).unwrap().title.clone(), d)).collect();
    let names: Vec<_> = names.iter().map(|(t, d)| (t.as_str(), *d)).collect();
    assert_eq!(names, [("Patterns", 0), ("Events", 1), ("Guilds", 1), ("Ranks", 2), ("Deprecated", 0)]);
    assert_eq!(t.get("t.4").unwrap().icon.as_deref(), Some("🗑"));
}

#[test]
fn every_way_people_point_at_a_tab_counts_as_a_reference() {
    let linked = |url: &str| {
        let mut p = Para::default();
        p.push_text("any words", Style { link: Some(url.into()), ..Default::default() });
        Doc { blocks: vec![Block::Para(p)] }.references("a-B_9")
    };
    for url in [
        "#tab=t.x",
        "#heading=h.y&tab=t.x",
        "#bookmark=b&tab=t.x",
        "https://docs.google.com/document/d/a-B_9/edit?tab=t.x",
        "https://docs.google.com/document/d/a-B_9/edit?tab=t.x#heading=h.y",
        "https://docs.google.com/document/u/0/d/a-B_9/edit?usp=sharing&tab=t.x",
    ] {
        assert_eq!(linked(url), ["t.x"], "{url}");
    }
    for url in [
        "https://docs.google.com/document/d/another/edit?tab=t.x",
        "https://docs.google.com/document/d/a-B_9/edit",
        "https://example.com/document/d/a-B_9/edit?tab=t.x",
        "https://docs.google.com/spreadsheets/d/a-B_9/edit?tab=t.x",
        "#heading=h.y",
    ] {
        assert!(linked(url).is_empty(), "{url}");
    }
    // Pasted as plain text, never turned into a link.
    let d = text_doc(&[
        "see https://docs.google.com/document/d/DOC/edit?tab=t.one, and (https://docs.google.com/document/d/DOC/edit?tab=t.two).",
        "again https://docs.google.com/document/d/DOC/edit?tab=t.one",
    ]);
    assert_eq!(d.references("DOC"), ["t.one", "t.two"]);
}

#[test]
fn merging_keeps_both_sides() {
    let base = text_doc(&["one", "two", "three"]);
    let mine = text_doc(&["one!", "two", "three"]);
    let theirs = text_doc(&["one", "two", "three", "four"]);
    assert_eq!(merge(&base, &mine, &theirs), text_doc(&["one!", "two", "three", "four"]));
    // The same paragraph, in different places.
    let base = text_doc(&["the quick fox"]);
    let mine = text_doc(&["the very quick fox"]);
    let theirs = text_doc(&["the quick fox jumps"]);
    assert_eq!(merge(&base, &mine, &theirs), text_doc(&["the very quick fox jumps"]));
    // A real collision loses neither word.
    let got = merge(&text_doc(&["a b"]), &text_doc(&["a mine"]), &text_doc(&["a theirs"])).plain();
    assert!(got.contains("mine") && got.contains("theirs"));
}

#[test]
fn merging_formatting_while_typing_does_not_duplicate() {
    let base = text_doc(&["foo"]);
    let mine = text_doc(&["foo bar"]);
    let bold = Style { bold: true, ..Default::default() };
    let mut p = Para::default();
    p.push_text("foo", bold.clone());
    let theirs = Doc { blocks: vec![Block::Para(p.clone())] };
    p.push_text(" bar", Style::default());
    assert_eq!(merge(&base, &mine, &theirs), Doc { blocks: vec![Block::Para(p)] });
}

#[test]
fn our_own_words_coming_back_are_not_doubled() {
    let base = text_doc(&["one"]);
    // Saved, but the answer never came; meanwhile both sides went on.
    let mine = text_doc(&["one", "x", "y", "end and more"]);
    let theirs = text_doc(&["THEIRS one", "x", "y", "end"]);
    assert_eq!(merge(&base, &mine, &theirs), text_doc(&["THEIRS one", "x", "y", "end and more"]));
}

#[test]
fn the_caret_stays_in_its_words() {
    let old = text_doc(&["one", "two"]);
    let new = text_doc(&["zero", "one and", "two"]);
    assert_eq!(follow(&old, &new, 5), 14); // t|wo
    assert_eq!(follow(&old, &new, 7), 16); // the end
    assert_eq!(follow(&old, &old, 3), 3);
}

fn page(id: &str, parent: Option<&str>, order: f64) -> Page {
    Page { id: id.into(), title: id.into(), parent: parent.map(Into::into), order, icon: None }
}
fn shape(t: &Tree) -> String {
    t.walk().iter().map(|(id, d)| format!("{}{id} ", "-".repeat(*d))).collect::<String>().trim().into()
}

#[test]
fn nesting_order_and_moves() {
    let mut t = Tree::new([page("a", None, 1.0), page("b", None, 0.0), page("c", Some("a"), 0.0), page("d", Some("c"), 0.0)]);
    assert_eq!(shape(&t), "b a -c --d");
    assert_eq!(t.ancestors("d"), ["a", "c"]);
    assert!(!t.can_move("a", Some("d")) && !t.can_move("a", Some("a")));
    assert!(t.can_move("d", Some("b")) && t.can_move("d", None));
    let order = t.order_at(None, 1, Some("d"));
    t.update("d", |p| (p.parent, p.order) = (None, order));
    assert_eq!(shape(&t), "b d a -c");
}

#[test]
fn orphans_and_loops_stay_visible() {
    let t = Tree::new([page("x", Some("gone"), 0.0), page("a", Some("b"), 0.0), page("b", Some("a"), 0.0)]);
    assert_eq!(t.walk().len(), 3);
}

#[test]
fn deleting_a_page_takes_what_is_inside_it() {
    let mut t = Tree::new([page("a", None, 0.0), page("m", None, 1.0), page("k", Some("m"), 0.0), page("l", Some("k"), 1.0)]);
    assert_eq!(t.remove("m"), ["m", "k", "l"]);
    assert_eq!(shape(&t), "a");
}

fn ids(n: usize) -> Vec<String> {
    (0..n).map(|i| i.to_string()).collect()
}
fn edge(a: usize, b: usize) -> (String, String) {
    (a.to_string(), b.to_string())
}

#[test]
fn the_graph_settles_with_links_short_and_nodes_apart() {
    let n = 60;
    let mut g = Graph::default();
    g.set(&ids(n), &(1..n).map(|i| edge((i - 1) / 4, i)).collect::<Vec<_>>());
    g.settle(2000);
    assert!(!g.is_moving());
    for i in 0..n {
        for j in i + 1..n {
            let (a, b) = (&g.nodes[i], &g.nodes[j]);
            assert!((a.x - b.x).hypot(a.y - b.y) > a.radius + b.radius, "{i} and {j} overlap");
        }
    }
    let mean = g.links.iter().map(|&(a, b)| (g.nodes[a].x - g.nodes[b].x).hypot(g.nodes[a].y - g.nodes[b].y)).sum::<f64>()
        / g.links.len() as f64;
    assert!((60.0..220.0).contains(&mean), "mean link length {mean}");
}

#[test]
fn new_links_move_nodes_instead_of_teleporting_them() {
    let mut g = Graph::default();
    g.set(&ids(6), &[edge(0, 1), edge(1, 2), edge(3, 4), edge(4, 5)]);
    g.settle(2000);
    let before = g.nodes.clone();
    g.set(&ids(6), &[edge(0, 5), edge(1, 4)]);
    assert!(before.iter().zip(&g.nodes).all(|(a, b)| (a.x, a.y) == (b.x, b.y)));
    assert!(g.is_moving());
    let far = |g: &Graph| (g.nodes[0].x - g.nodes[5].x).hypot(g.nodes[0].y - g.nodes[5].y);
    g.settle(2000);
    assert!((60.0..140.0).contains(&far(&g)), "{}", far(&g));
}

#[test]
fn dragging_a_node_pulls_its_neighbour() {
    let mut g = Graph::default();
    g.set(&ids(2), &[edge(0, 1)]);
    g.settle(2000);
    let before = g.nodes[1].clone();
    for _ in 0..120 {
        g.hold(0, 600.0, 0.0);
        g.step();
    }
    assert_eq!((g.nodes[0].x, g.nodes[0].y), (600.0, 0.0));
    assert!(g.nodes[1].x > before.x + 200.0);
    g.release(0, 0.0, 0.0);
    g.settle(3000);
    assert!(!g.is_moving());
}

fn crossings(g: &Graph) -> usize {
    let p = |i: usize| (g.nodes[i].x, g.nodes[i].y);
    let side = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| (b.0 - a.0) * (c.1 - a.1) > (b.1 - a.1) * (c.0 - a.0);
    let mut n = 0;
    for (i, &(a, b)) in g.links.iter().enumerate() {
        for &(c, d) in &g.links[..i] {
            if a == c || a == d || b == c || b == d {
                continue;
            }
            let (a, b, c, d) = (p(a), p(b), p(c), p(d));
            n += (side(a, b, c) != side(a, b, d) && side(c, d, a) != side(c, d, b)) as usize;
        }
    }
    n
}

#[test]
fn a_hierarchy_untangles() {
    let n = 40;
    let tree: Vec<_> = (4..n).map(|i| edge((i - 4) / 3, i)).collect();
    let web: Vec<_> = (0..n).map(|i| edge(i, (i * 17 + 5) % n)).collect();
    let mut g = Graph::default();
    g.set(&ids(n), &tree);
    g.settle(2000);
    let cold = crossings(&g);
    // There and back again, from a layout that has nothing to do with it.
    g.set(&ids(n), &web);
    g.settle(2000);
    g.set(&ids(n), &tree);
    g.settle(2000);
    let back = crossings(&g);
    assert!(cold == 0 && back <= 3, "{cold} crossings at first, {back} after switching");
}

/// Switching from an unrelated set of links and back, over many workspaces.
#[test]
fn switching_modes_ends_up_readable() {
    let mut seed = 7u64;
    let mut below = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % n
    };
    let (mut crossed, mut touching, mut links) = (0, 0, 0);
    for _ in 0..60 {
        let n = 12 + below(30);
        let tree: Vec<_> = (3..n).map(|i| edge(below(i), i)).collect();
        let web: Vec<_> = (0..n).map(|i| edge(i, below(n))).collect();
        let mut g = Graph::default();
        g.set(&ids(n), &web);
        g.settle(2000);
        g.set(&ids(n), &tree);
        g.settle(2000);
        crossed += crossings(&g);
        links += g.links.len();
        for i in 0..n {
            for j in 0..i {
                let (a, b) = (&g.nodes[i], &g.nodes[j]);
                touching += ((a.x - b.x).hypot(a.y - b.y) < a.radius + b.radius + 4.0) as usize;
            }
        }
    }
    assert!(crossed * 100 < links * 3, "{crossed} crossings in {links} links");
    assert_eq!(touching, 0);
}

#[test]
fn reads_images_and_comments() {
    let image = |uri: &str| json!({ "embeddedObject": {
        "size": { "width": { "magnitude": 72, "unit": "PT" } }, "imageProperties": { "contentUri": uri } } });
    let words = |a: u32, b: u32, t: &str| json!({ "startIndex": a, "endIndex": b, "textRun": { "content": t } });
    let post = |id: &str, text: &str| json!({ "postId": id, "content": text, "author": { "displayName": "Ann", "me": true } });
    let book = gdoc::parse_book(&json!({
        "documentId": "D", "title": "Doc",
        "comments": [
            { "commentId": "late", "anchorId": "a2", "headPost": post("1", "second"), "status": "RESOLVED" },
            { "commentId": "lost", "anchorId": "gone", "headPost": post("2", "nowhere"), "plainTextQuote": "old" },
            { "commentId": "first", "anchorId": "a1", "headPost": post("3", "first"), "status": "OPEN",
              "replies": [post("4", "yes"), { "postId": "5", "deleted": true }] },
        ],
        "tabs": [{ "tabProperties": { "tabId": "t.0", "title": "A" }, "documentTab": {
            "inlineObjects": { "i": { "inlineObjectProperties": image("https://x.googleusercontent.com/i") } },
            "positionedObjects": { "p": { "positionedObjectProperties": image("https://x.googleusercontent.com/p") } },
            "commentAnchors": {
                "a2": { "anchorId": "a2", "ranges": [{ "startIndex": 5, "endIndex": 7 }] },
                "a1": { "anchorId": "a1", "ranges": [{ "startIndex": 1, "endIndex": 4 }] },
            },
            "body": { "content": [
                { "endIndex": 1, "sectionBreak": {} },
                { "startIndex": 1, "endIndex": 8, "paragraph": { "paragraphStyle": { "alignment": "CENTER" }, "elements": [
                    words(1, 4, "🦀a"), { "startIndex": 4, "endIndex": 5, "inlineObjectElement": { "inlineObjectId": "i" } },
                    words(5, 8, "bc\n") ] } },
                { "startIndex": 8, "endIndex": 11, "paragraph": { "positionedObjectIds": ["p"], "elements": [words(8, 11, "hi\n")] } },
                { "startIndex": 11, "endIndex": 20, "table": { "tableRows": [{ "tableCells": [{ "content": [] }, { "content": [
                    { "paragraph": { "elements": [{ "inlineObjectElement": { "inlineObjectId": "i" } }] } }] }] }] } },
                { "startIndex": 20, "endIndex": 21, "paragraph": { "elements": [words(20, 21, "\n")] } },
            ] },
        } }],
    }));
    let doc = &book.tabs[0].1;
    let Block::Para(p) = &doc.blocks[0] else { panic!() };
    assert_eq!(p.style.align, Align::Center);
    assert!(matches!(&p.inlines[1], Inline::Atom(a) if a.width == Some(96) && a.image.as_deref() == Some("https://x.googleusercontent.com/i")));
    let Block::Opaque(o) = &doc.blocks[1] else { panic!() };
    assert_eq!((o.label.as_str(), o.images[0].src.as_str()), ("hi", "https://x.googleusercontent.com/p"));
    let Block::Opaque(o) = &doc.blocks[2] else { panic!() };
    assert_eq!(o.images[0].cell, Some((0, 1)));

    let ids: Vec<&str> = book.comments.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["first", "late", "lost"]);
    let first = &book.comments[0];
    // The crab is one cell but two of Google's units.
    let place = first.place.clone().unwrap();
    assert_eq!((place.from, place.to, first.posts.len()), (0, 2, 2));
    assert_eq!(graphlo_core::sync::index_of(doc, place.to), 4);
    assert!(book.comments[1].resolved && book.comments[2].place.is_none());
}
