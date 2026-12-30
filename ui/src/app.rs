//! The state of the app, and everything that changes it.
//!
//! One Google Doc is open at a time: the book. Its tabs are the pages. A book
//! is always read whole, and written one tab at a time.

use crate::backend::{Backend, Error, Found};
use crate::shell::{self, Account};
use crate::{google, store};
use gloo_timers::future::TimeoutFuture;
use graphlo_core::doc::Doc;
use graphlo_core::gdoc::Book;
use graphlo_core::merge::merge;
use graphlo_core::tree::{Page, Tree};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;

const SAVE_AFTER: u32 = 1200;
const REFRESH_EVERY: u32 = 20_000;
const DRAFT: &str = "graphlo.draft.";
const VIEW: &str = "graphlo.view";
const LAST: &str = "graphlo.last";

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
    OpenDoc,
    Delete(String),
    Link,
}

/// One tab. `base` is what the server has, `current` what is on screen.
struct Session {
    base: Doc,
    current: Doc,
}

/// What is known about a book besides what is on screen.
#[derive(Default)]
struct Shelf {
    sessions: HashMap<String, Session>,
    revision: Option<String>,
    /// Drive's stamp for the last change, to see when to read it again.
    modified: String,
    saving: bool,
    /// Changes to the tabs themselves that Google has not confirmed yet.
    pending: u32,
    /// Counts the starts and ends of everything written. A book asked for on
    /// one side of either is out of date on the other.
    epoch: u32,
    edits: u32,
}

#[derive(Serialize, Deserialize)]
struct Draft {
    base: Doc,
    current: Doc,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Last {
    id: String,
    title: String,
    tab: Option<String>,
}

thread_local! {
    static SHELVES: RefCell<HashMap<String, Shelf>> = RefCell::default();
}

fn shelf<T>(book: &str, f: impl FnOnce(&mut Shelf) -> T) -> T {
    SHELVES.with_borrow_mut(|s| match s.get_mut(book) {
        Some(s) => f(s),
        None => f(s.entry(book.into()).or_default()),
    })
}

fn draft_key(book: &str, tab: &str) -> String {
    format!("{DRAFT}{book}/{tab}")
}

#[derive(Clone, Copy)]
pub struct App {
    pub backend: RwSignal<Backend>,
    pub account: RwSignal<Account>,
    pub book: RwSignal<Option<Found>>,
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
    /// The page being renamed in the sidebar.
    pub renaming: RwSignal<Option<String>>,
}

impl App {
    pub fn new() -> App {
        let (layout, links) = store::get(VIEW).unwrap_or((Layout::Split, Links::Hierarchy));
        let app = App {
            backend: RwSignal::new(Backend::Sample),
            account: RwSignal::new(Account::default()),
            book: RwSignal::new(None),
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
            renaming: RwSignal::new(None),
        };
        Effect::new(move || store::set(VIEW, &(app.layout.get(), app.links.get())));
        Effect::new(move || {
            let (book, tab) = (app.book.get(), app.current.get());
            if app.backend.get_untracked() == Backend::Google && tab.is_some() {
                if let Some(b) = book {
                    store::set(LAST, &Last { id: b.id, title: b.title, tab });
                }
            }
        });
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
                if document().visibility_state() == web_sys::VisibilityState::Visible {
                    app.refresh().await;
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
    pub fn book_id(self) -> String {
        self.book.with_untracked(|b| b.as_ref().map(|b| b.id.clone()).unwrap_or_default())
    }

    // ---- Books ----

    /// Goes back to the doc that was open last, or asks for one.
    async fn start(self) {
        self.status.set(Status::Saved);
        match self.backend.get_untracked() {
            Backend::Sample => {
                let docs = Backend::Sample.docs("").await.unwrap_or_default();
                if let Some(d) = docs.into_iter().next() {
                    self.show_book(d, None).await;
                }
            }
            Backend::Google => match store::get::<Last>(LAST) {
                Some(l) => self.show_book(Found { id: l.id, title: l.title }, l.tab).await,
                None => {
                    self.close_book();
                    self.dialog.set(Dialog::OpenDoc);
                }
            },
        }
    }

    fn close_book(self) {
        self.book.set(None);
        self.current.set(None);
        self.renaming.set(None);
        self.tree.set(Tree::default());
        self.refs.set(HashMap::new());
        self.loading.set(false);
    }

    pub fn open_book(self, book: Found, tab: Option<String>) {
        let old = self.book_id();
        if old == book.id {
            if let Some(t) = tab {
                self.open(&t);
            }
            return;
        }
        spawn_local(async move {
            self.show_book(book, tab).await;
        });
        spawn_local(self.save(old)); // Do not wait for the pause in typing.
    }

    async fn show_book(self, book: Found, tab: Option<String>) {
        self.close_book();
        self.loading.set(true);
        self.current.set(tab);
        let id = book.id.clone();
        self.book.set(Some(book));
        let ok = self.fetch(&id).await;
        if self.book_id() != id {
            return; // Something else was opened meanwhile.
        }
        self.loading.set(false);
        if !ok && self.tree.with_untracked(Tree::is_empty) {
            self.close_book();
            if self.account.with_untracked(|a| a.signed_in) {
                self.dialog.set(Dialog::OpenDoc);
            }
        }
    }

    pub fn create_book(self, title: String) {
        spawn_local(async move {
            match self.backend.get_untracked().create_doc(&title).await {
                Ok(b) => self.open_book(b, None),
                Err(e) => self.problem(e),
            }
        });
    }

    /// Reads the open doc again if it changed.
    pub async fn refresh(self) {
        let id = self.book_id();
        if self.backend.get_untracked() != Backend::Google || id.is_empty() {
            return;
        }
        match self.backend.get_untracked().modified(&id).await {
            Ok(stamp) => {
                if shelf(&id, |s| s.modified != stamp) && self.fetch(&id).await {
                    shelf(&id, |s| s.modified = stamp);
                }
                let trouble = matches!(self.status.get_untracked(), Status::Problem(_));
                if trouble && self.unsaved() == 0 {
                    self.status.set(Status::Saved);
                }
            }
            Err(e) => self.problem(e),
        }
    }

    async fn fetch(self, id: &str) -> bool {
        for _ in 0..40 {
            let asked = shelf(id, |s| s.epoch);
            match self.backend.get_untracked().load(id).await {
                Ok(book) => {
                    if shelf(id, |s| !s.saving && s.epoch == asked) {
                        self.receive(book);
                        return true;
                    }
                }
                Err(e) => {
                    self.problem(e);
                    return false;
                }
            }
            TimeoutFuture::new(200).await;
        }
        false
    }

    /// Takes in a book as the server has it, keeping local edits.
    fn receive(self, book: Book) {
        let id = book.id.clone();
        let (changed, refs, dirty, settled) = shelf(&id, |s| {
            s.revision = book.revision;
            s.sessions.retain(|tab, _| book.tabs.iter().any(|(p, _)| p.id == *tab));
            let mut changed = vec![];
            let mut refs = HashMap::new();
            for (page, doc) in &book.tabs {
                let mut fresh = false;
                let session = s.sessions.entry(page.id.clone()).or_insert_with(|| {
                    fresh = true;
                    match store::get::<Draft>(&draft_key(&id, &page.id)) {
                        Some(d) => Session { base: d.base, current: d.current },
                        None => Session { base: doc.clone(), current: doc.clone() },
                    }
                });
                if session.take(doc.clone()) || fresh {
                    changed.push(page.id.clone());
                }
                session.keep_draft(&id, &page.id);
                refs.insert(page.id.clone(), session.current.references(&id));
            }
            (changed, refs, s.is_dirty(), s.pending == 0)
        });
        if self.book_id() == id {
            if self.refs.with_untracked(|r| *r != refs) {
                self.refs.set(refs);
            }
            if settled {
                let tree = Tree::new(book.tabs.into_iter().map(|t| t.0));
                if self.tree.with_untracked(|t| *t != tree) {
                    self.tree.set(tree);
                }
                let here = self.current.get_untracked();
                let there = |t: &Tree| here.as_ref().is_some_and(|c| t.get(c).is_some());
                if !self.tree.with_untracked(there) {
                    let first = self.tree.with_untracked(|t| t.children(None).first().cloned());
                    self.current.set(first);
                }
            }
            if self.book.with_untracked(|b| b.as_ref().is_some_and(|b| b.title != book.title)) {
                self.book.set(Some(Found { id: id.clone(), title: book.title }));
            }
            if self.current.with_untracked(|c| c.as_ref().is_some_and(|c| changed.contains(c))) {
                self.redraw.update(|n| *n += 1);
            }
        }
        if dirty {
            self.save_soon(&id);
        }
    }

    // ---- Text ----

    pub fn open(self, id: &str) {
        if self.current.get_untracked().as_deref() != Some(id) {
            self.current.set(Some(id.into()));
        }
    }

    /// The document on screen, once it has arrived.
    pub fn document(self) -> Option<Doc> {
        let tab = self.current.get_untracked()?;
        shelf(&self.book_id(), |s| s.sessions.get(&tab).map(|s| s.current.clone()))
    }

    pub fn edited(self, doc: Doc) {
        let (book, Some(tab)) = (self.book_id(), self.current.get_untracked()) else { return };
        let refs = doc.references(&book);
        if self.refs.with_untracked(|r| r.get(&tab) != Some(&refs)) {
            self.refs.update(|r| {
                r.insert(tab.clone(), refs);
            });
        }
        let dirty = shelf(&book, |s| {
            let Some(s) = s.sessions.get_mut(&tab) else { return false };
            if s.current == doc {
                return false;
            }
            s.current = doc;
            s.keep_draft(&book, &tab);
            true
        });
        if dirty {
            self.save_soon(&book);
        }
    }

    fn unsaved(self) -> usize {
        SHELVES.with_borrow(|s| s.values().filter(|s| s.is_dirty()).count())
    }

    fn save_soon(self, book: &str) {
        self.status.set(Status::Saving);
        let book = book.to_string();
        let edits = shelf(&book, |s| {
            s.edits += 1;
            s.edits
        });
        spawn_local(async move {
            TimeoutFuture::new(SAVE_AFTER).await;
            if shelf(&book, |s| s.edits) == edits {
                self.save(book).await;
            }
        });
    }

    /// Writes every changed tab of a book, one after the other.
    async fn save(self, book: String) {
        let backend = self.backend.get_untracked();
        loop {
            let work = shelf(&book, |s| {
                if s.saving {
                    return None;
                }
                let (tab, session) = s.sessions.iter().find(|(_, s)| s.base != s.current)?;
                let work = (tab.clone(), session.base.clone(), session.current.clone(), s.revision.clone());
                s.saving = true;
                s.epoch += 1;
                Some(work)
            });
            let Some((tab, base, target, revision)) = work else { break };
            let result = backend.save(&book, &tab, &base, &target, revision.as_deref()).await;
            shelf(&book, |s| {
                s.saving = false;
                s.epoch += 1;
                if result.is_ok() {
                    if let Some(s) = s.sessions.get_mut(&tab) {
                        s.base = target; // What the server was asked to become.
                    }
                }
            });
            match result {
                Ok(b) => self.receive(b),
                Err(Error::Conflict(b)) => self.receive(*b),
                Err(e) => {
                    let retry = matches!(e, Error::Offline);
                    self.problem(e);
                    if !retry {
                        return;
                    }
                    TimeoutFuture::new(10_000).await;
                }
            }
        }
        if self.unsaved() == 0 {
            self.status.set(Status::Saved);
        }
    }

    // ---- Pages ----

    /// Runs a change to the tabs themselves, then reads the book back.
    async fn restructure<T>(self, book: &str, change: impl Future<Output = Result<T, Error>>) -> Option<T> {
        shelf(book, |s| {
            s.pending += 1;
            s.epoch += 1;
        });
        let result = change.await;
        shelf(book, |s| {
            s.pending -= 1;
            s.epoch += 1;
        });
        let failure = result.as_ref().err().map(ToString::to_string);
        self.fetch(book).await;
        if let Some(e) = failure {
            self.problem(e); // After the read, which put the tree right.
        }
        result.ok()
    }

    pub fn create(self, title: String, parent: Option<String>, then: impl FnOnce(Page) + 'static) {
        let book = self.book_id();
        let index = self.tree.with_untracked(|t| t.children(parent.as_deref()).len());
        spawn_local(async move {
            let backend = self.backend.get_untracked();
            let made = self.restructure(&book, backend.add(&book, &title, parent.as_deref(), index)).await;
            if let Some(p) = made.and_then(|id| self.tree.with_untracked(|t| t.get(&id).cloned())) {
                then(p);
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

    pub fn rename(self, id: String, title: String) {
        let title = match title.trim() {
            "" => "Untitled".to_string(),
            t => t.to_string(),
        };
        if self.tree.with_untracked(|t| t.get(&id).is_none_or(|p| p.title == title)) {
            return;
        }
        self.tree.update(|t| t.update(&id, |p| p.title = title.clone()));
        let book = self.book_id();
        spawn_local(async move {
            let backend = self.backend.get_untracked();
            self.restructure(&book, backend.rename(&book, &id, &title)).await;
        });
    }

    /// Puts a page at `index` among the children of `parent`, counted without
    /// the page itself.
    pub fn place(self, id: String, parent: Option<String>, index: usize) {
        if !self.tree.with_untracked(|t| t.can_move(&id, parent.as_deref())) {
            return;
        }
        let siblings = |t: &Tree| t.children(parent.as_deref()).iter().filter(|c| **c != id).count();
        let index = index.min(self.tree.with_untracked(siblings));
        let was = self.tree.with_untracked(|t| t.children(parent.as_deref()).iter().position(|c| *c == id));
        if was == Some(index) {
            return;
        }
        let order = self.tree.with_untracked(|t| t.order_at(parent.as_deref(), index, Some(&id)));
        self.tree.update(|t| t.update(&id, |p| (p.parent, p.order) = (parent.clone(), order)));
        let book = self.book_id();
        spawn_local(async move {
            let backend = self.backend.get_untracked();
            let landed = || {
                self.tree.with_untracked(|t| t.children(parent.as_deref()).iter().position(|c| *c == id))
            };
            let busy = || shelf(&book, |s| s.pending > 0) || self.book_id() != book;
            let to = parent.as_deref();
            if self.restructure(&book, backend.place(&book, &id, to, index)).await.is_none() || busy() {
                return;
            }
            // Google does not say whether the index counts the tab that is
            // moving. When it does, moving down lands one short.
            if was.is_some_and(|w| w < index) && landed().is_some_and(|l| l + 1 == index) {
                let again = self.restructure(&book, backend.place(&book, &id, to, index + 1)).await;
                if again.is_none() || busy() {
                    return;
                }
            }
            if landed() != Some(index) {
                self.problem("Google Docs kept this tab where it was.");
            }
        });
    }

    /// Deletes a page with everything inside it.
    pub fn delete(self, id: String) {
        let gone = self.tree.with_untracked(|t| t.clone().remove(&id));
        if gone.len() >= self.tree.with_untracked(Tree::len) {
            return self.problem("A Google Doc needs at least one tab.");
        }
        let book = self.book_id();
        let here = self.current.with_untracked(|c| c.as_ref().is_some_and(|c| gone.contains(c)));
        let up = self.tree.with_untracked(|t| t.parent(&id).map(String::from));
        spawn_local(async move {
            let backend = self.backend.get_untracked();
            if self.restructure(&book, backend.delete(&book, &id)).await.is_none() {
                return;
            }
            gone.iter().for_each(|t| store::remove(&draft_key(&book, t)));
            // The first page is shown by now. The one it was in is closer.
            if let Some(up) = up.filter(|_| here) {
                self.open(&up);
            }
        });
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
        if self.backend.get_untracked() == Backend::Google && self.book.with_untracked(Option::is_some) {
            // Signed in again halfway: carry on where it stopped.
            let books: Vec<String> = SHELVES.with_borrow(|s| s.keys().cloned().collect());
            self.status.set(Status::Saving);
            books.into_iter().for_each(|b| spawn_local(self.save(b)));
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
            SHELVES.with_borrow_mut(HashMap::clear);
            store::remove(LAST);
            self.start().await;
        });
    }
}

impl Shelf {
    fn is_dirty(&self) -> bool {
        self.sessions.values().any(|s| s.base != s.current)
    }
}

impl Session {
    /// Returns whether what is on screen changed.
    fn take(&mut self, theirs: Doc) -> bool {
        let merged = merge(&self.base, &self.current, &theirs);
        self.base = theirs;
        let changed = merged != self.current;
        // Even without a change this refreshes image addresses.
        self.current = merged;
        changed
    }

    fn keep_draft(&self, book: &str, tab: &str) {
        let key = draft_key(book, tab);
        if self.base == self.current {
            store::remove(&key);
        } else {
            store::set(&key, &Draft { base: self.base.clone(), current: self.current.clone() });
        }
    }
}
