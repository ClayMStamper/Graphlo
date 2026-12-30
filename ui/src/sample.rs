//! A workspace to try Graphlo with before connecting Google. It lives in this
//! browser's storage and is never sent anywhere.

use crate::store;
use graphlo_core::doc::*;
use graphlo_core::gdoc::Remote;
use graphlo_core::tree::Page;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const KEY: &str = "graphlo.sample";

#[derive(Serialize, Deserialize, Default)]
struct Data {
    pages: Vec<Page>,
    docs: BTreeMap<String, Doc>,
    next: u32,
}

fn data() -> Data {
    store::get(KEY).unwrap_or_else(|| {
        let d = seed();
        store::set(KEY, &d);
        d
    })
}
fn change<T>(f: impl FnOnce(&mut Data) -> T) -> T {
    let mut d = data();
    let out = f(&mut d);
    store::set(KEY, &d);
    out
}

pub fn pages() -> Vec<Page> {
    data().pages
}
pub fn create(title: &str, parent: Option<&str>, order: f64) -> Page {
    change(|d| {
        d.next += 1;
        let p = Page {
            id: format!("sample-new-{}", d.next),
            title: title.into(),
            parent: parent.map(Into::into),
            order,
            version: "0".into(),
        };
        d.pages.push(p.clone());
        d.docs.insert(p.id.clone(), Doc::empty());
        p
    })
}
pub fn edit(id: &str, f: impl FnOnce(&mut Page)) {
    change(|d| d.pages.iter_mut().find(|p| p.id == id).map(f));
}
pub fn trash(id: &str) {
    change(|d| {
        d.pages.retain(|p| p.id != id);
        d.docs.remove(id);
    })
}
pub fn load(id: &str) -> Option<Remote> {
    Some(Remote { doc: data().docs.remove(id)?, revision: None })
}
pub fn save(id: &str, doc: &Doc) {
    change(|d| {
        d.docs.insert(id.into(), doc.clone());
        if let Some(p) = d.pages.iter_mut().find(|p| p.id == id) {
            p.version = format!("{}", p.version.parse::<u64>().unwrap_or(0) + 1);
        }
    })
}

/// `(id, parent, title, text)`. In the text, `[[id]]` points at a page and the
/// usual Markdown marks start a heading or a list item.
const SEED: &[(&str, &str, &str, &str)] = &[
    ("start", "", "Start here", "Graphlo shows your Google Docs as pages that sit inside each other and point at each other.\n## Try it\n- Type @ to point at another page, like this: [[trips]]\n- Drag pages in the sidebar to nest them\n- Switch the graph between Hierarchy and References and watch it rearrange\n- Grab a node and throw it\n## When you are ready\nThis sample stays on your computer. Connect Google from the bottom of the sidebar to work on real docs."),
    ("trips", "", "Trips", "Everything about going places. Shared costs are tracked in [[budget]]."),
    ("lisbon", "trips", "Lisbon in May", "Four nights. Flights are booked, the rest is open.\n## Before leaving\n1. Go through the [[packing]]\n2. Check the [[passport]]\n3. Ask Sam about the cat, see [[cat]]\n## Food\nCompare with what worked in [[kyoto]]."),
    ("kyoto", "trips", "Kyoto, last autumn", "Best meals first. The dashi recipe came home with us: [[dashi]]."),
    ("packing", "trips", "Packing list", "- Chargers\n- Rain jacket\n- [[passport]]"),
    ("home", "", "Home", "How the place runs."),
    ("budget", "home", "Budget", "Rent, food, and the fund for [[lisbon]] and [[garden]]."),
    ("passport", "home", "Passports and papers", "Where each document is and when it runs out."),
    ("cat", "home", "Looking after the cat", "Two meals a day. The vet's number is on the fridge."),
    ("garden", "home", "Garden", "What is growing, and where."),
    ("herbs", "garden", "Herbs", "Shiso and thyme are doing well. Both end up in [[recipes]]."),
    ("tomatoes", "garden", "Tomatoes", "Six plants this year. Surplus goes into [[sauce]]."),
    ("recipes", "", "Recipes", "Keepers only."),
    ("dashi", "recipes", "Dashi", "Kombu, bonito, patience. From [[kyoto]]."),
    ("sauce", "recipes", "Tomato sauce", "Uses the glut from [[tomatoes]], with thyme from [[herbs]]."),
    ("bread", "recipes", "Weekend bread", "Start on Friday night."),
];

fn seed() -> Data {
    let id = |s: &str| format!("sample-{s}");
    let mut d = Data::default();
    for (i, (name, parent, title, text)) in SEED.iter().enumerate() {
        d.pages.push(Page {
            id: id(name),
            title: title.to_string(),
            parent: (!parent.is_empty()).then(|| id(parent)),
            order: i as f64,
            version: "1".into(),
        });
        let blocks = text
            .lines()
            .map(|line| {
                let list = |k| ParaStyle { list: Some((k, 0)), ..Default::default() };
                let (style, mut rest) = if let Some(r) = line.strip_prefix("## ") {
                    (ParaStyle { kind: ParaKind::Heading(2), list: None }, r)
                } else if let Some(r) = line.strip_prefix("- ") {
                    (list(ListKind::Bullet), r)
                } else if line.starts_with(|c: char| c.is_ascii_digit()) && line[1..].starts_with(". ") {
                    (list(ListKind::Number), &line[3..])
                } else {
                    (ParaStyle::default(), line)
                };
                let mut p = Para { style, inlines: vec![] };
                while let Some((before, after)) = rest.split_once("[[") {
                    let (name, tail) = after.split_once("]]").expect("closed reference");
                    let title = SEED.iter().find(|s| s.0 == name).expect("known page").2;
                    p.push_text(before, Style::default());
                    p.push_text(title, Style { link: Some(doc_url(&id(name))), ..Default::default() });
                    rest = tail;
                }
                p.push_text(rest, Style::default());
                Block::Para(p)
            })
            .collect();
        d.docs.insert(id(name), Doc { blocks });
    }
    d
}
