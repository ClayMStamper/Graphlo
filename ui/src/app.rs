//! The state of the app, and everything that changes it.
//!
//! One Google Doc is open at a time: the book. Its tabs are the pages. A book
//! is always read whole, and written one tab at a time.

use crate::backend::{Backend, Edit, Error, Found};
use crate::shell::{self, Account};
use crate::{google, images, store};
use gloo_timers::future::TimeoutFuture;
use graphlo_core::comments::{self, Action, Comment};
use graphlo_core::doc::*;
use graphlo_core::gdoc::Book;
use graphlo_core::merge::merge;
use graphlo_core::sync::{follow, index_of, renamed, without_images};
use graphlo_core::tree::{Page, Tree};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;

const SAVE_AFTER: u32 = 1200;
const REFRESH_EVERY: u32 = 20_000;
const DRAFT: &str = "graphlo.draft.";
const VIEW: &str = "graphlo.view";
const LAST: &str = "graphlo.last";
const SIDE: &str = "graphlo.side";
/// How many visited pages to remember.
const TRAIL: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    Page,
    Split,
    Graph,
}

/// What the panel on the right shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Chat,
    Comments,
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

/// A change to what is known of an image.
pub type Touch = Arc<dyn Fn(&mut Atom) + Send + Sync>;

#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    None,
    Search,
    Connect,
    OpenDoc,
    Delete(String),
    Link,
    Settings,
    Shortcuts,
}

/// A piece of a page: the selection, for one.
#[derive(Clone, Debug, PartialEq)]
pub struct Picked {
    pub tab: String,
    pub from: usize,
    pub to: usize,
    pub text: String,
    /// The page as it was then, which says what the positions mean.
    pub doc: Doc,
}

/// Visited pages, and which of them this is.
#[derive(Default)]
struct Trail {
    stops: Vec<(Found, String)>,
    at: usize,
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
    comments: Vec<Comment>,
    /// Images that were deleted on purpose.
    gone: HashSet<String>,
    /// Images on their way up. Nothing is saved until they are there.
    hold: u32,
    /// When the images were last asked for again.
    renewed: f64,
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
    static VISITED: RefCell<Trail> = RefCell::default();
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
    pub side: RwSignal<Option<Side>>,
    pub sidebar: RwSignal<bool>,
    pub comments: RwSignal<Vec<Comment>>,
    /// The comment that is lit up in the text.
    pub comment: RwSignal<Option<String>>,
    /// What a new comment will be about, while it is being written.
    pub noting: RwSignal<Option<Picked>>,
    pub picked: RwSignal<Option<Picked>>,
    /// A place to scroll to as soon as its page is shown.
    pub jump: RwSignal<Option<(String, usize, usize)>>,
    /// Told about every change to what is known of an image: its key first.
    touched: StoredValue<Option<Callback<(String, Touch)>>>,
    /// Whether there are pages to go back and forward to.
    pub ways: RwSignal<(bool, bool)>,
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
            side: RwSignal::new(store::get(SIDE).unwrap_or(None)),
            sidebar: RwSignal::new(true),
            comments: RwSignal::new(vec![]),
            comment: RwSignal::new(None),
            noting: RwSignal::new(None),
            picked: RwSignal::new(None),
            jump: RwSignal::new(None),
            touched: StoredValue::new(None),
            ways: RwSignal::new((false, false)),
        };
        Effect::new(move || store::set(SIDE, &app.side.get()));
        Effect::new(move || {
            if let (Some(b), Some(tab)) = (app.book.get(), app.current.get()) {
                app.visit(b, tab);
            }
        });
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
                    spawn_local(google::sweep());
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
        self.comments.set(vec![]);
        self.comment.set(None);
        self.noting.set(None);
        self.picked.set(None);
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
                // Whether a comment counts as a change of the file is not said.
                let watching = self.side.get_untracked() == Some(Side::Comments);
                if (watching || shelf(&id, |s| s.modified != stamp)) && self.fetch(&id).await {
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
        // Moved in Google Docs, or by us when the answer got lost.
        let renamed: Vec<_> = shelf(&id, |s| {
            let pairs = |(p, doc): &(Page, Doc)| s.sessions.get(&p.id).map(|s| renamed(&s.base, doc)).unwrap_or_default();
            book.tabs.iter().flat_map(pairs).collect()
        });
        for (old, new) in renamed {
            self.rename_image(&id, &old, &new);
        }
        let (changed, refs, dirty, settled) = shelf(&id, |s| {
            s.revision = book.revision;
            s.comments = book.comments.clone();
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
            if self.comments.with_untracked(|c| *c != book.comments) {
                self.comments.set(book.comments);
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

    pub fn page_doc(self, tab: &str) -> Option<Doc> {
        shelf(&self.book_id(), |s| s.sessions.get(tab).map(|s| s.current.clone()))
    }

    pub fn edited(self, doc: Doc) {
        if let Some(tab) = self.current.get_untracked() {
            self.put(tab, doc);
        }
    }

    /// Takes in a new state of any page. It is not drawn.
    pub fn put(self, tab: String, doc: Doc) {
        let book = self.book_id();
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

    /// Google's addresses for images only last half an hour. Returns whether
    /// there are new ones.
    pub async fn renew_images(self) -> bool {
        let (id, now) = (self.book_id(), js_sys::Date::now());
        let due = shelf(&id, |s| now - std::mem::replace(&mut s.renewed, now) > 60_000.0);
        due && self.backend.get_untracked() == Backend::Google && self.fetch(&id).await
    }

    /// Saves without waiting for a pause in the typing.
    pub fn save_now(self) {
        spawn_local(self.save(self.book_id()));
    }

    /// Saves, and returns whether everything arrived.
    pub async fn settle(self) -> bool {
        let book = self.book_id();
        for _ in 0..60 {
            if !shelf(&book, |s| s.saving) {
                self.save(book.clone()).await;
                if !shelf(&book, |s| s.saving || s.is_dirty()) {
                    return true;
                }
                if matches!(self.status.get_untracked(), Status::Problem(_)) {
                    return false;
                }
            }
            TimeoutFuture::new(250).await;
        }
        false
    }

    // ---- Visited pages ----

    fn visit(self, book: Found, tab: String) {
        let ways = VISITED.with_borrow_mut(|v| {
            let here = v.stops.get(v.at).is_some_and(|(b, t)| b.id == book.id && *t == tab);
            if !here {
                v.stops.truncate(v.at + 1);
                v.stops.push((book, tab));
                if v.stops.len() > TRAIL {
                    v.stops.remove(0);
                }
                v.at = v.stops.len() - 1;
            }
            (v.at > 0, v.at + 1 < v.stops.len())
        });
        self.ways.set(ways);
    }

    /// To the page visited before this one, or after it.
    pub fn travel(self, back: bool) {
        let book = self.book_id();
        let stop = VISITED.with_borrow_mut(|v| {
            loop {
                let to = if back { v.at.checked_sub(1)? } else { v.at + 1 };
                let (b, tab) = v.stops.get(to)?.clone();
                // A page that has been deleted since is left out.
                if b.id == book && self.tree.with_untracked(|t| t.get(&tab).is_none()) {
                    v.stops.remove(to);
                    v.at -= back as usize;
                    continue;
                }
                v.at = to;
                return Some((b, tab));
            }
        });
        if let Some((b, tab)) = stop {
            self.open_book(b, Some(tab));
        }
    }

    /// To the next page in the sidebar, or the one before.
    pub fn neighbour(self, by: isize) {
        let next = self.tree.with_untracked(|t| {
            let all = t.walk();
            let here = self.current.get_untracked()?;
            let at = all.iter().position(|(id, _)| *id == here)?.checked_add_signed(by)?;
            all.get(at).map(|(id, _)| id.clone())
        });
        if let Some(id) = next {
            self.open(&id);
        }
    }

    // ---- Comments ----

    /// Where a comment is in the page as it is now.
    pub fn place_of(self, c: &Comment) -> Option<(String, usize, usize)> {
        let p = c.place.as_ref()?;
        let (from, to) = shelf(&self.book_id(), |s| {
            let s = s.sessions.get(&p.tab)?;
            if s.base == s.current {
                return Some((p.from, p.to));
            }
            // By its last character, so that it does not grow at the end.
            let last = follow(&s.base, &s.current, p.to - 1);
            Some((follow(&s.base, &s.current, p.from), last + 1))
        })?;
        (from < to).then(|| (p.tab.clone(), from, to))
    }

    /// Goes to the text that a comment is about.
    pub fn show_comment(self, c: &Comment) {
        self.comment.set(Some(c.id.clone()));
        if let Some((tab, from, to)) = self.place_of(c) {
            self.open(&tab);
            self.jump.set(Some((tab, from, to)));
        }
    }

    pub async fn add_comment(self, about: Picked, words: String) -> Result<(), String> {
        let book = self.book_id();
        for _ in 0..3 {
            // Google has to have the text before a comment can be put on it.
            if !self.settle().await {
                return Err("The page has to be saved first.".into());
            }
            let at = shelf(&book, |s| {
                let base = &s.sessions.get(&about.tab)?.base;
                let mut from = follow(&about.doc, base, about.from);
                let mut to = follow(&about.doc, base, about.to.max(1) - 1) + 1;
                let cells = base.cells();
                while from < to && cells.get(from).is_some_and(Cell::is_nl) {
                    from += 1;
                }
                while from < to && cells.get(to - 1).is_none_or(Cell::is_nl) {
                    to -= 1;
                }
                (from < to).then(|| (index_of(base, from), index_of(base, to), s.revision.clone()))
            });
            let Some((from, to, revision)) = at else { return Err("The text it was about is gone.".into()) };
            let req = comments::insert(&about.tab, from, to, &words);
            match self.backend.get_untracked().annotate(&book, req, revision.as_deref()).await {
                Ok(()) => {
                    self.fetch(&book).await;
                    return Ok(());
                }
                // Most likely someone typed something. Look again.
                Err(Error::Refused(400, why)) => {
                    let old = revision;
                    self.fetch(&book).await;
                    if shelf(&book, |s| s.revision == old) {
                        return Err(Error::Refused(400, why).to_string());
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("The doc keeps changing. Try again in a moment.".into())
    }

    async fn annotate(self, request: serde_json::Value) -> Result<(), String> {
        let book = self.book_id();
        self.backend.get_untracked().annotate(&book, request, None).await.map_err(|e| e.to_string())?;
        self.fetch(&book).await;
        Ok(())
    }
    pub async fn reply(self, comment: String, words: String) -> Result<(), String> {
        self.annotate(comments::reply(&comment, &words)).await
    }
    pub async fn resolve(self, comment: String, action: Action) -> Result<(), String> {
        self.annotate(comments::act(&comment, action)).await
    }
    pub async fn delete_comment(self, comment: String, post: Option<String>) -> Result<(), String> {
        self.annotate(comments::delete(&comment, post.as_deref())).await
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
        let mut trouble = None;
        loop {
            let work = shelf(&book, |s| {
                if s.saving || s.hold > 0 {
                    return None;
                }
                let (tab, session) = s.sessions.iter().find(|(_, s)| s.base != s.current)?;
                let work = (tab.clone(), session.base.clone(), session.current.clone(), s.revision.clone(), s.gone.clone());
                s.saving = true;
                s.epoch += 1;
                Some(work)
            });
            let Some((tab, base, target, revision, gone)) = work else { break };
            let result = {
                let edit = Edit { base: &base, target: &target, gone: &gone };
                backend.save(&book, &tab, edit, revision.as_deref()).await
            };
            shelf(&book, |s| {
                s.saving = false;
                s.epoch += 1;
                if result.is_ok() {
                    if let Some(s) = s.sessions.get_mut(&tab) {
                        s.base = target.clone(); // What the server was asked to become.
                    }
                    s.gone.retain(|k| !gone.contains(k));
                }
            });
            match result {
                Ok((b, renamed)) => {
                    for (old, new) in renamed {
                        self.rename_image(&book, &old, &new);
                    }
                    self.receive(b);
                }
                Err(Error::Conflict(b)) => self.receive(*b),
                Err(e @ Error::Image(_)) => {
                    trouble = Some(e);
                    let still = without_images(&base, &target);
                    shelf(&book, |s| {
                        if let Some(s) = s.sessions.get_mut(&tab) {
                            s.current = merge(&target, &s.current, &still);
                        }
                    });
                    self.redraw.update(|n| *n += 1);
                }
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
        if let Some(e) = trouble {
            self.problem(e);
        } else if self.unsaved() == 0 {
            self.status.set(Status::Saved);
        }
    }

    // ---- Images ----

    pub fn on_touch(self, f: Callback<(String, Touch)>) {
        self.touched.set_value(Some(f));
    }

    /// Changes what is known of an image, wherever it is remembered.
    fn touch(self, book: &str, key: &str, change: Touch) {
        shelf(book, |s| {
            for s in s.sessions.values_mut() {
                for a in s.base.atoms_mut().chain(s.current.atoms_mut()).filter(|a| a.key == key) {
                    change(a);
                }
            }
        });
        if self.book_id() == book {
            if let Some(f) = self.touched.get_value() {
                f.run((key.into(), change));
            }
        }
    }
    fn rename_image(self, book: &str, old: &str, new: &str) {
        images::rename(old, new);
        let new = new.to_string();
        self.touch(book, old, Arc::new(move |a| a.key = new.clone()));
    }

    /// Says that an image went on purpose, or that it is wanted after all.
    pub fn let_go(self, key: &str, go: bool) {
        shelf(&self.book_id(), |s| if go { s.gone.insert(key.into()) } else { s.gone.remove(key) });
    }

    /// Whether Google has this image in one of the pages.
    pub fn has_image(self, key: &str) -> bool {
        shelf(&self.book_id(), |s| s.sessions.values().any(|s| s.base.atoms().any(|a| a.key == key)))
    }

    /// Uploads an image that is on the page already, and then saves. Has to be
    /// called before the page with the image is handed over.
    pub fn supply(self, key: String) {
        let Some(blob) = images::blob(&key) else { return };
        let (book, backend) = (self.book_id(), self.backend.get_untracked());
        shelf(&book, |s| s.hold += 1);
        self.status.set(Status::Saving);
        spawn_local(async move {
            let staged = backend.stage(&blob).await;
            let failure = match &staged {
                Ok((_, address)) => {
                    let address = address.clone();
                    self.touch(&book, &key, Arc::new(move |a| a.image = Some(address.clone())));
                    None
                }
                Err(e) => {
                    self.take_out(&book, &key);
                    Some(e.to_string())
                }
            };
            shelf(&book, |s| s.hold -= 1);
            self.save(book.clone()).await;
            if let Some(e) = failure {
                self.status.set(Status::Problem(format!("The image was not added. {e}")));
            }
            let Ok((temporary, _)) = staged else { return };
            // Google copies the image when it is inserted.
            for _ in 0..600 {
                if !shelf(&book, |s| s.saving || s.hold > 0 || s.is_dirty()) {
                    return google::unstage(&temporary).await;
                }
                TimeoutFuture::new(1000).await;
            }
        });
    }

    /// Removes an image that could not be uploaded.
    fn take_out(self, book: &str, key: &str) {
        shelf(book, |s| {
            for s in s.sessions.values_mut() {
                if s.current.atoms().any(|a| a.key == key) {
                    s.current = without(&s.current, key);
                }
            }
        });
        if self.book_id() == book {
            self.redraw.update(|n| *n += 1);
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
            VISITED.take();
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

/// The page without one of its images. A line that had only the image goes too.
pub fn without(doc: &Doc, key: &str) -> Doc {
    let is = |i: &Inline| matches!(i, Inline::Atom(a) if a.key == key);
    let mut doc = doc.clone();
    let lines = doc.blocks.len();
    doc.blocks.retain(|b| lines == 1 || !matches!(b, Block::Para(p) if matches!(&p.inlines[..], [i] if is(i))));
    for b in &mut doc.blocks {
        if let Block::Para(p) = b {
            p.inlines.retain(|i| !is(i));
        }
    }
    // Pieces of text that are next to each other now become one.
    let doc = Doc::from_cells(doc.cells());
    if matches!(doc.blocks.last(), Some(Block::Para(_))) { doc } else { closed(&doc) }
}
/// A Google Doc cannot end with a table.
fn closed(doc: &Doc) -> Doc {
    Doc { blocks: doc.blocks.iter().cloned().chain([Block::Para(Para::default())]).collect() }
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
