//! A doc to try Graphlo with before connecting Google. It lives on this
//! computer and is never sent anywhere.

use crate::backend::Found;
use crate::store;
use graphlo_core::doc::*;
use graphlo_core::gdoc::Book;
use graphlo_core::tree::{Page, Tree};
use serde::{Deserialize, Serialize};

const KEY: &str = "graphlo.sample.tabs";
const ID: &str = "sample";
const TITLE: &str = "Household";

#[derive(Serialize, Deserialize, Default)]
struct Data {
    tabs: Vec<(Page, Doc)>,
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
fn tree(d: &Data) -> Tree {
    Tree::new(d.tabs.iter().map(|t| t.0.clone()))
}

pub fn found() -> Found {
    Found { id: ID.into(), title: TITLE.into() }
}
pub fn load() -> Book {
    Book { id: ID.into(), title: TITLE.into(), revision: None, tabs: data().tabs, comments: vec![] }
}
pub fn save(tab: &str, doc: &Doc) -> Book {
    change(|d| {
        if let Some(t) = d.tabs.iter_mut().find(|t| t.0.id == tab) {
            t.1 = doc.clone();
        }
    });
    load()
}
pub fn add(title: &str, parent: Option<&str>) -> String {
    change(|d| {
        d.next += 1;
        let id = format!("t.new{}", d.next);
        let order = tree(d).order_at(parent, usize::MAX, None);
        let page = Page { id: id.clone(), title: title.into(), parent: parent.map(Into::into), order, icon: None };
        d.tabs.push((page, Doc::empty()));
        id
    })
}
fn edit(tab: &str, f: impl FnOnce(&mut Page)) {
    change(|d| d.tabs.iter_mut().find(|t| t.0.id == tab).map(|t| f(&mut t.0)));
}
pub fn rename(tab: &str, title: &str) {
    edit(tab, |p| p.title = title.into());
}
pub fn place(tab: &str, parent: Option<&str>, index: usize) {
    let order = tree(&data()).order_at(parent, index, Some(tab));
    edit(tab, |p| (p.parent, p.order) = (parent.map(Into::into), order));
}
pub fn delete(tab: &str) {
    change(|d| {
        let gone = tree(d).remove(tab);
        d.tabs.retain(|t| !gone.contains(&t.0.id));
    })
}

/// `(id, parent, title, text)`. In the text, `[[id]]` points at a page and the
/// usual Markdown marks start a heading or a list item.
const SEED: &[(&str, &str, &str, &str)] = &[
    ("start", "", "Start here", "Graphlo opens a Google Doc and shows its tabs as pages that sit inside each other and point at each other.\n## Try it\n- Type @ to point at another page, like this: [[trips]]\n- Drag pages in the sidebar to nest them, or right-click one for more\n- Switch the graph between Hierarchy and References and watch it rearrange\n- Grab a node and throw it\n## When you are ready\nThis sample stays on your computer. Connect Google from the bottom of the sidebar to open a real doc."),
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
    let id = |s: &str| format!("t.{s}");
    let mut d = Data::default();
    for (i, (name, parent, title, text)) in SEED.iter().enumerate() {
        let page = Page {
            id: id(name),
            title: title.to_string(),
            parent: (!parent.is_empty()).then(|| id(parent)),
            order: i as f64,
            icon: None,
        };
        let blocks = text
            .lines()
            .map(|line| {
                let list = |k| ParaStyle { list: Some((k, 0)), ..Default::default() };
                let (style, mut rest) = if let Some(r) = line.strip_prefix("## ") {
                    (ParaStyle { kind: ParaKind::Heading(2), ..Default::default() }, r)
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
                    p.push_text(title, Style { link: Some(tab_link(&id(name))), ..Default::default() });
                    rest = tail;
                }
                p.push_text(rest, Style::default());
                Block::Para(p)
            })
            .collect();
        d.tabs.push((page, Doc { blocks }));
    }
    d
}
