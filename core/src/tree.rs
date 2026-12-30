//! The page hierarchy. Each page only stores its parent and a sort key, so
//! moving one page never rewrites another.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub id: String,
    pub title: String,
    pub parent: Option<String>,
    pub order: f64,
    /// Changes whenever the content does.
    pub version: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    pages: HashMap<String, Page>,
    children: HashMap<Option<String>, Vec<String>>,
}

impl Tree {
    pub fn new(pages: impl IntoIterator<Item = Page>) -> Tree {
        let mut t = Tree { pages: pages.into_iter().map(|p| (p.id.clone(), p)).collect(), children: HashMap::new() };
        t.index();
        t
    }

    fn index(&mut self) {
        // A page whose parent is gone shows up at the top. So does one page of
        // any loop, which two people moving pages at once can create.
        let mut parent: HashMap<&str, Option<&str>> = self
            .pages
            .values()
            .map(|p| (&*p.id, p.parent.as_deref().filter(|x| self.pages.contains_key(*x))))
            .collect();
        let mut ids: Vec<&str> = parent.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let mut seen = HashSet::from([id]);
            let mut at = id;
            while let Some(up) = parent[at] {
                if !seen.insert(up) {
                    parent.insert(at, None);
                    break;
                }
                at = up;
            }
        }
        let mut children: HashMap<Option<String>, Vec<String>> = HashMap::new();
        for (id, up) in parent {
            children.entry(up.map(Into::into)).or_default().push(id.into());
        }
        for list in children.values_mut() {
            list.sort_by(|a, b| {
                let (a, b) = (&self.pages[a], &self.pages[b]);
                a.order.total_cmp(&b.order).then_with(|| a.id.cmp(&b.id))
            });
        }
        self.children = children;
    }

    pub fn get(&self, id: &str) -> Option<&Page> {
        self.pages.get(id)
    }
    pub fn len(&self) -> usize {
        self.pages.len()
    }
    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }
    pub fn pages(&self) -> impl Iterator<Item = &Page> {
        self.pages.values()
    }
    pub fn insert(&mut self, page: Page) {
        self.pages.insert(page.id.clone(), page);
        self.index();
    }
    pub fn update(&mut self, id: &str, f: impl FnOnce(&mut Page)) {
        if let Some(p) = self.pages.get_mut(id) {
            f(p);
            self.index();
        }
    }
    pub fn children(&self, id: Option<&str>) -> &[String] {
        self.children.get(&id.map(String::from)).map_or(&[], Vec::as_slice)
    }
    /// The parent as shown, which is `None` for an orphan.
    pub fn parent(&self, id: &str) -> Option<&str> {
        self.children
            .iter()
            .find(|(_, c)| c.iter().any(|x| x == id))
            .and_then(|(p, _)| p.as_deref())
    }
    /// From the top down to the page's parent.
    pub fn ancestors(&self, id: &str) -> Vec<String> {
        let mut out = vec![];
        let mut at = self.parent(id);
        while let Some(p) = at {
            out.push(p.to_string());
            at = self.parent(p);
        }
        out.reverse();
        out
    }
    /// All pages, parents before children, with their depth.
    pub fn walk(&self) -> Vec<(String, usize)> {
        fn go(t: &Tree, id: Option<&str>, depth: usize, out: &mut Vec<(String, usize)>) {
            for c in t.children(id) {
                out.push((c.clone(), depth));
                go(t, Some(c), depth + 1, out);
            }
        }
        let mut out = vec![];
        go(self, None, 0, &mut out);
        out
    }
    pub fn can_move(&self, id: &str, to: Option<&str>) -> bool {
        to.is_none_or(|to| to != id && !self.ancestors(to).iter().any(|a| a == id))
    }
    /// The sort key that puts `id` at `index` among the children of `parent`,
    /// counted without `id` itself.
    pub fn order_at(&self, parent: Option<&str>, index: usize, id: Option<&str>) -> f64 {
        let orders: Vec<f64> = self
            .children(parent)
            .iter()
            .filter(|c| Some(c.as_str()) != id)
            .map(|c| self.pages[c].order)
            .collect();
        let index = index.min(orders.len());
        match (index.checked_sub(1).map(|i| orders[i]), orders.get(index)) {
            (None, None) => 0.0,
            (Some(a), None) => a + 1.0,
            (None, Some(b)) => b - 1.0,
            (Some(a), Some(b)) => (a + b) / 2.0,
        }
    }
    /// Removes one page and returns the children that need a new parent, which
    /// is the removed page's own.
    pub fn remove(&mut self, id: &str) -> Vec<Page> {
        let up = self.parent(id).map(String::from);
        let kids = self.children(Some(id)).to_vec();
        let order = self.get(id).map_or(0.0, |p| p.order);
        self.pages.remove(id);
        let n = kids.len() as f64;
        let mut moved = vec![];
        for (i, k) in kids.iter().enumerate() {
            if let Some(p) = self.pages.get_mut(k) {
                p.parent = up.clone();
                p.order = order + i as f64 / (n * 1024.0);
                moved.push(p.clone());
            }
        }
        self.index();
        moved
    }

    /// Parent and child, for every nested page.
    pub fn edges(&self) -> Vec<(String, String)> {
        self.children
            .iter()
            .filter_map(|(p, c)| p.as_ref().map(|p| c.iter().map(|c| (p.clone(), c.clone()))))
            .flatten()
            .collect()
    }
}
