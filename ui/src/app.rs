//! The state of the app, and everything that changes it.

use crate::backend::{Backend, Error, Found};
use crate::shell::{self, Account};
use crate::{google, store};
use graphlo_core::doc::Doc;
use graphlo_core::gdoc::Remote;
use graphlo_core::merge::merge;
use graphlo_core::tree::{Page, Tree};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

const SAVE_AFTER: u32 = 1200;
const REFRESH_EVERY: u32 = 20_000;
const DRAFT: &str = "graphlo.draft.";
const REFS: &str = "graphlo.refs";
const VIEW: &str = "graphlo.view";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    Page,
    Split,
    Graph,
}

/// What the lines in the graph stand for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Links {
    Hierarchy,
    References,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Saved,
    Saving,
    Problem(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    None,
    Search,
    Connect,
    AddDocs,
    Delete(String),
    Link,
}

/// An open document. `base` is what the server has, `current` what is on screen.
struct Session {
    base: Doc,
    current: Doc,
    revision: Option<String>,
    saving: bool,
    /// Counts the starts and ends of saves. A document asked for on one side
    /// of either is out of date on the other.
    saves: u32,
    edits: u32,
}

#[derive(Serialize, Deserialize)]
struct Draft {
    base: Doc,
    current: Doc,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Seen {
    version: String,
    refs: Vec<String>,
}

thread_local! {
    static SESSIONS: RefCell<HashMap<String, Session>> = RefCell::default();
    static SEEN: RefCell<HashMap<String, Seen>> = RefCell::default();
    /// Drive's search lags behind its own changes, so pages just created or
    /// deleted here are remembered for a while. The time is when they expire.
    static RECENT: RefCell<HashMap<String, (f64, Option<Page>)>> = RefCell::default();
    static CHANGES: Cell<u32> = const { Cell::new(0) };
    static SCANNING: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone, Copy)]
pub struct App {
    pub backend: RwSignal<Backend>,
    pub account: RwSignal<Account>,
    pub tree: RwSignal<Tree>,
    pub refs: RwSignal<HashMap<String, Vec<String>>>,
    pub current: RwSignal<Option<String>>,
    pub layout: RwSignal<Layout>,
    pub links: RwSignal<Links>,
    pub status: RwSignal<Status>,
    pub dialog: RwSignal<Dialog>,
    /// Bumped when the document on screen has to be drawn again.
    pub redraw: RwSignal<u32>,
    pub loading: RwSignal<bool>,
    /// The page whose title should get the keyboard, once it is shown.
    pub name_me: RwSignal<Option<String>>,
}

fn changed_here() {
    CHANGES.set(CHANGES.get() + 1);
}

fn saves(id: &str) -> u32 {
    SESSIONS.with_borrow(|s| s.get(id).map_or(0, |s| s.saves))
}

impl App {
    pub fn new() -> App {
        let (layout, links) = store::get(VIEW).unwrap_or((Layout::Split, Links::Hierarchy));
        let app = App {
            backend: RwSignal::new(Backend::Sample),
            account: RwSignal::new(Account::default()),
            tree: RwSignal::new(Tree::default()),
            refs: RwSignal::new(HashMap::new()),
            current: RwSignal::new(None),
            layout: RwSignal::new(layout),
            links: RwSignal::new(links),
            status: RwSignal::new(Status::Saved),
            dialog: RwSignal::new(Dialog::None),
            redraw: RwSignal::new(0),
            loading: RwSignal::new(true),
            name_me: RwSignal::new(None),
        };
        SEEN.set(store::get(REFS).unwrap_or_default());
        Effect::new(move || store::set(VIEW, &(app.layout.get(), app.links.get())));
        spawn_local(async move {
            if let Ok(a) = shell::account().await {
                let ready = a.signed_in;
                app.account.set(a);
                if ready {
                    app.backend.set(Backend::Google);
                }
            }
            app.start().await;
        });
        spawn_local(async move {
            loop {
                TimeoutFuture::new(REFRESH_EVERY).await;
                let visible = document().visibility_state() == web_sys::VisibilityState::Visible;
                if visible && app.backend.get_untracked() == Backend::Google {
                    let _ = app.refresh().await;
                }
            }
        });
        app
    }

    pub fn provide() -> App {
        let app = App::new();
        provide_context(app);
        app
    }
    pub fn get() -> App {
        expect_context()
    }

    fn problem(self, e: impl ToString) {
        self.status.set(Status::Problem(e.to_string()));
    }

    /// Reads the workspace from scratch.
    async fn start(self) {
        self.loading.set(true);
        RECENT.with_borrow_mut(HashMap::clear); // Those were another workspace's.
        changed_here();
        self.tree.set(Tree::default());
        self.refs.set(HashMap::new());
        self.current.set(None);
        self.status.set(Status::Saved);
        let ok = self.refresh().await;
        self.loading.set(false);
        if ok {
            let first = self.tree.with_untracked(|t| t.walk().first().map(|(id, _)| id.clone()));
            if let Some(id) = first {
                self.open(&id);
            }
            self.resume_drafts();
        }
    }

    /// Unsaved work from a previous run, or from before signing out.
    fn resume_drafts(self) {
        for key in store::keys(DRAFT) {
            let id = key[DRAFT.len()..].to_string();
            if self.tree.with_untracked(|t| t.get(&id).is_some()) {
                spawn_local(async move { self.fetch(&id).await });
            }
        }
    }

    pub async fn refresh(self) -> bool {
        let backend = self.backend.get_untracked();
        let before = CHANGES.get();
        let mut pages = match backend.pages().await {
            Ok(p) => p,
            Err(e) => {
                self.problem(e);
                return false;
            }
        };
        if self.backend.get_untracked() != backend || CHANGES.get() != before {
            return true; // Stale already; the next round will do.
        }
        let now = js_sys::Date::now();
        RECENT.with_borrow_mut(|recent| {
            recent.retain(|_, (until, _)| *until > now);
            for (id, (_, page)) in recent.iter() {
                match page {
                    None => pages.retain(|p| p.id != *id),
                    Some(p) if !pages.iter().any(|q| q.id == *id) => pages.push(p.clone()),
                    _ => {}
                }
            }
        });
        let tree = Tree::new(pages);
        if self.tree.with_untracked(|t| *t != tree) {
            self.tree.set(tree);
        }
        if matches!(self.status.get_untracked(), Status::Problem(_)) && self.unsaved() == 0 {
            self.status.set(Status::Saved);
        }
        spawn_local(self.scan());
        true
    }

    fn unsaved(self) -> usize {
        SESSIONS.with_borrow(|s| s.values().filter(|s| s.base != s.current).count())
    }

    /// Reads every doc that changed since it was last read, for its references.
    async fn scan(self) {
        if SCANNING.replace(true) {
            return;
        }
        let mut todo = vec![];
        let known = SEEN.with_borrow(|seen| {
            self.tree.with_untracked(|t| {
                let mut known = HashMap::new();
                for p in t.pages() {
                    match seen.get(&p.id) {
                        Some(s) => {
                            known.insert(p.id.clone(), s.refs.clone());
                            if s.version != p.version {
                                todo.push(p.clone());
                            }
                        }
                        None => todo.push(p.clone()),
                    }
                }
                known
            })
        });
        self.refs.update(|r| {
            for (id, refs) in known {
                r.entry(id).or_insert(refs);
            }
        });
        let backend = self.backend.get_untracked();
        for batch in todo.chunks(4) {
            let loads = batch.iter().map(|p| async move { (p, saves(&p.id), backend.load(&p.id).await) });
            for (p, asked, got) in join_all(loads).await {
                if self.backend.get_untracked() != backend {
                    SCANNING.set(false);
                    return;
                }
                if let Ok(remote) = got {
                    let refs = remote.doc.references();
                    let seen = Seen { version: p.version.clone(), refs: refs.clone() };
                    if SESSIONS.with_borrow(|s| s.contains_key(&p.id)) {
                        if !self.receive(&p.id, remote, asked) {
                            continue; // Read again next time.
                        }
                    } else {
                        self.set_refs(&p.id, refs);
                    }
                    SEEN.with_borrow_mut(|s| s.insert(p.id.clone(), seen));
                }
            }
        }
        if !todo.is_empty() && backend == Backend::Google {
            SEEN.with_borrow(|s| store::set(REFS, s));
        }
        SCANNING.set(false);
    }

    fn set_refs(self, id: &str, refs: Vec<String>) {
        if self.refs.with_untracked(|r| r.get(id) != Some(&refs)) {
            self.refs.update(|r| {
                r.insert(id.into(), refs);
            });
        }
    }

    // ---- Documents ----

    pub fn open(self, id: &str) {
        if self.current.get_untracked().as_deref() == Some(id) {
            return;
        }
        self.current.set(Some(id.into()));
        self.redraw.update(|n| *n += 1);
        let id = id.to_string();
        spawn_local(async move { self.fetch(&id).await });
    }

    /// The document on screen, once it has arrived.
    pub fn document(self) -> Option<Doc> {
        let id = self.current.get_untracked()?;
        SESSIONS.with_borrow(|s| s.get(&id).map(|s| s.current.clone()))
    }

    async fn fetch(self, id: &str) {
        let saves = saves(id);
        match self.backend.get_untracked().load(id).await {
            Ok(remote) => {
                self.receive(id, remote, saves);
            }
            Err(e) => self.problem(e),
        }
    }

    /// Takes in the document as the server has it, keeping local edits. `saves`
    /// is the count from when it was asked for. Returns whether it was used.
    fn receive(self, id: &str, remote: Remote, asked: u32) -> bool {
        let saving = SESSIONS.with_borrow(|s| s.get(id).is_some_and(|s| s.saving));
        if saving || saves(id) != asked {
            return false; // Every save reads the document back itself.
        }
        let (redraw, save, refs) = SESSIONS.with_borrow_mut(|all| {
            let fresh = !all.contains_key(id);
            let s = all.entry(id.into()).or_insert_with(|| {
                let draft = store::get::<Draft>(&format!("{DRAFT}{id}"));
                let (base, current) = match draft {
                    Some(d) => (d.base, d.current),
                    None => (remote.doc.clone(), remote.doc.clone()),
                };
                Session { base, current, revision: None, saving: false, saves: 0, edits: 0 }
            });
            let redraw = s.take(remote) || fresh;
            (redraw, s.base != s.current, s.current.references())
        });
        self.set_refs(id, refs);
        if redraw {
            self.redraw_if_open(id);
        }
        if save {
            self.save_soon(id);
        }
        true
    }

    fn redraw_if_open(self, id: &str) {
        if self.current.get_untracked().as_deref() == Some(id) {
            self.redraw.update(|n| *n += 1);
        }
    }

    pub fn edited(self, doc: Doc) {
        let Some(id) = self.current.get_untracked() else { return };
        self.set_refs(&id, doc.references());
        let dirty = SESSIONS.with_borrow_mut(|all| {
            let Some(s) = all.get_mut(&id) else { return false };
            if s.current == doc {
                return false;
            }
            s.current = doc;
            s.keep_draft(&id);
            true
        });
        if dirty {
            self.save_soon(&id);
        }
    }

    fn save_soon(self, id: &str) {
        self.status.set(Status::Saving);
        let id = id.to_string();
        let edits = SESSIONS.with_borrow_mut(|all| {
            all.get_mut(&id).map(|s| {
                s.edits += 1;
                s.edits
            })
        });
        spawn_local(async move {
            TimeoutFuture::new(SAVE_AFTER).await;
            let latest = SESSIONS.with_borrow(|all| all.get(&id).map(|s| s.edits));
            if latest == edits {
                self.save(id).await;
            }
        });
    }

    async fn save(self, id: String) {
        let backend = self.backend.get_untracked();
        loop {
            let work = SESSIONS.with_borrow_mut(|all| {
                let s = all.get_mut(&id)?;
                if s.saving || s.base == s.current {
                    return None;
                }
                s.saving = true;
                s.saves += 1;
                Some((s.base.clone(), s.current.clone(), s.revision.clone()))
            });
            let Some((base, target, revision)) = work else { break };
            let result = backend.save(&id, &base, &target, revision.as_deref()).await;
            let (redraw, failed) = SESSIONS.with_borrow_mut(|all| {
                let Some(s) = all.get_mut(&id) else { return (false, None) };
                s.saving = false;
                s.saves += 1;
                let out = match result {
                    Ok(remote) => {
                        s.base = target; // What the server was asked to become.
                        (s.take(remote), None)
                    }
                    Err(Error::Conflict(remote)) => (s.take(*remote), None),
                    Err(e) => (false, Some(e)),
                };
                s.keep_draft(&id);
                out
            });
            if redraw {
                self.redraw_if_open(&id);
            }
            if let Some(e) = failed {
                let retry = matches!(e, Error::Offline);
                self.problem(e);
                if retry {
                    TimeoutFuture::new(10_000).await;
                    continue;
                }
                return;
            }
        }
        if self.unsaved() == 0 {
            self.status.set(Status::Saved);
        }
    }

    // ---- Pages ----

    pub fn create(self, title: String, parent: Option<String>, then: impl FnOnce(Page) + 'static) {
        let order = self.tree.with_untracked(|t| t.order_at(parent.as_deref(), usize::MAX, None));
        spawn_local(async move {
            changed_here();
            match self.backend.get_untracked().create(&title, parent.as_deref(), order).await {
                Ok(p) => {
                    changed_here();
                    let until = js_sys::Date::now() + 90_000.0;
                    RECENT.with_borrow_mut(|r| r.insert(p.id.clone(), (until, Some(p.clone()))));
                    self.tree.update(|t| t.insert(p.clone()));
                    then(p);
                }
                Err(e) => self.problem(e),
            }
        });
    }

    pub fn new_page(self, parent: Option<String>) {
        self.create("Untitled".into(), parent, move |p| {
            if self.layout.get_untracked() == Layout::Graph {
                self.layout.set(Layout::Split);
            }
            self.name_me.set(Some(p.id.clone()));
            self.open(&p.id);
        });
    }

    fn update_page(self, id: &str, f: impl Fn(&mut Page)) {
        changed_here();
        self.tree.update(|t| t.update(id, &f));
        RECENT.with_borrow_mut(|r| {
            if let Some((_, Some(p))) = r.get_mut(id) {
                f(p);
            }
        });
    }

    pub fn rename(self, id: String, title: String) {
        let title = match title.trim() {
            "" => "Untitled".to_string(),
            t => t.to_string(),
        };
        if self.tree.with_untracked(|t| t.get(&id).is_none_or(|p| p.title == title)) {
            return;
        }
        self.update_page(&id, |p| p.title = title.clone());
        spawn_local(async move {
            if let Err(e) = self.backend.get_untracked().rename(&id, &title).await {
                self.problem(e);
            }
            changed_here();
        });
    }

    /// Puts a page at `index` among the children of `parent`.
    pub fn place(self, id: String, parent: Option<String>, index: usize) {
        if !self.tree.with_untracked(|t| t.can_move(&id, parent.as_deref())) {
            return;
        }
        let order = self.tree.with_untracked(|t| t.order_at(parent.as_deref(), index, Some(&id)));
        self.store_place(id, parent, order);
    }

    fn store_place(self, id: String, parent: Option<String>, order: f64) {
        self.update_page(&id, |p| (p.parent, p.order) = (parent.clone(), order));
        spawn_local(async move {
            if let Err(e) = self.backend.get_untracked().place(&id, parent.as_deref(), order).await {
                self.problem(e);
            }
            changed_here();
        });
    }

    pub fn delete(self, id: String) {
        spawn_local(async move {
            if let Err(e) = self.backend.get_untracked().trash(&id).await {
                return self.problem(e);
            }
            changed_here();
            let until = js_sys::Date::now() + 90_000.0;
            RECENT.with_borrow_mut(|r| r.insert(id.clone(), (until, None)));
            SESSIONS.with_borrow_mut(|s| s.remove(&id));
            store::remove(&format!("{DRAFT}{id}"));
            let next = self.tree.with_untracked(|t| t.parent(&id).map(String::from));
            let mut moved = vec![];
            self.tree.update(|t| moved = t.remove(&id));
            for p in moved {
                self.store_place(p.id, p.parent, p.order);
            }
            self.refs.update(|r| {
                r.remove(&id);
            });
            if self.current.get_untracked().as_deref() == Some(id.as_str()) {
                let next = next.or_else(|| self.tree.with_untracked(|t| t.walk().first().map(|w| w.0.clone())));
                match next {
                    Some(n) => self.open(&n),
                    None => self.current.set(None),
                }
            }
        });
    }

    /// Makes pages out of docs that already exist.
    pub fn adopt(self, found: Found) {
        let order = self.tree.with_untracked(|t| t.order_at(None, usize::MAX, None));
        let page = Page { id: found.id, title: found.title, parent: None, order, version: String::new() };
        let until = js_sys::Date::now() + 90_000.0;
        RECENT.with_borrow_mut(|r| r.insert(page.id.clone(), (until, Some(page.clone()))));
        let id = page.id.clone();
        self.tree.update(|t| t.insert(page));
        self.store_place(id, None, order);
        spawn_local(self.scan());
    }

    /// Pages that point at this one.
    pub fn referenced_by(self, id: &str) -> Vec<(String, String)> {
        self.tree.with(|t| {
            self.refs.with(|r| {
                let mut out: Vec<_> = t
                    .pages()
                    .filter(|p| p.id != id && r.get(&p.id).is_some_and(|r| r.iter().any(|x| x == id)))
                    .map(|p| (p.id.clone(), p.title.clone()))
                    .collect();
                out.sort_by(|a, b| a.1.cmp(&b.1));
                out
            })
        })
    }

    /// Pages whose title has all of the words, best match first.
    pub fn matching(self, words: &str) -> Vec<Page> {
        let words = words.trim().to_lowercase();
        self.tree.with(|t| {
            let mut out: Vec<(u8, usize, Page)> = t
                .walk()
                .into_iter()
                .enumerate()
                .filter_map(|(i, (id, _))| {
                    let p = t.get(&id)?;
                    let title = p.title.to_lowercase();
                    let rank = if title.starts_with(&words) {
                        0
                    } else if title.split_whitespace().any(|w| w.starts_with(&words)) {
                        1
                    } else if words.split_whitespace().all(|w| title.contains(w)) {
                        2
                    } else {
                        return None;
                    };
                    Some((rank, i, p.clone()))
                })
                .collect();
            out.sort_by_key(|(rank, i, _)| (*rank, *i));
            out.into_iter().map(|(_, _, p)| p).collect()
        })
    }

    // ---- Account ----

    pub async fn sign_in(self, client: Option<(String, String)>, all_docs: bool) -> Result<(), String> {
        let account = shell::sign_in(client, all_docs).await?;
        self.account.set(account);
        google::forget();
        if self.backend.get_untracked() == Backend::Google && !self.tree.with_untracked(Tree::is_empty) {
            // Signed in again halfway: carry on where it stopped.
            self.status.set(Status::Saving);
            let ids: HashSet<String> = SESSIONS.with_borrow(|s| s.keys().cloned().collect());
            for id in ids {
                spawn_local(self.save(id));
            }
        } else {
            self.backend.set(Backend::Google);
            self.start().await;
        }
        Ok(())
    }

    pub fn sign_out(self) {
        spawn_local(async move {
            if let Err(e) = shell::sign_out().await {
                return self.problem(e);
            }
            google::forget();
            self.account.update(|a| a.signed_in = false);
            self.backend.set(Backend::Sample);
            SESSIONS.with_borrow_mut(|s| s.clear());
            self.start().await;
        });
    }
}

impl Session {
    /// Returns whether what is on screen changed.
    fn take(&mut self, remote: Remote) -> bool {
        let merged = merge(&self.base, &self.current, &remote.doc);
        self.base = remote.doc;
        self.revision = remote.revision;
        let changed = merged != self.current;
        // Even without a change this refreshes image addresses.
        self.current = merged;
        changed
    }

    fn keep_draft(&self, id: &str) {
        let key = format!("{DRAFT}{id}");
        if self.base == self.current {
            store::remove(&key);
        } else {
            store::set(&key, &Draft { base: self.base.clone(), current: self.current.clone() });
        }
    }
}

/// Runs a handful of futures at once.
async fn join_all<F: std::future::Future>(futures: impl IntoIterator<Item = F>) -> Vec<F::Output> {
    use std::task::Poll;
    let mut slots: Vec<_> = futures.into_iter().map(|f| (Box::pin(f), None)).collect();
    std::future::poll_fn(|cx| {
        let mut waiting = false;
        for (f, out) in &mut slots {
            if out.is_none() {
                match f.as_mut().poll(cx) {
                    Poll::Ready(v) => *out = Some(v),
                    Poll::Pending => waiting = true,
                }
            }
        }
        if waiting { Poll::Pending } else { Poll::Ready(()) }
    })
    .await;
    slots.into_iter().filter_map(|(_, out)| out).collect()
}
