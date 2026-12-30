//! The page editor. Typing is left to the browser; everything else (formatting,
//! lists, references, pasting, undo) is done on the document model and drawn
//! again, so what is on screen is always something Google Docs can hold.

use crate::app::{without, App, Dialog, Picked, Side, Status, Touch};
use crate::backend::Backend;
use crate::keys::Press;
use crate::menu::MenuBox;
use crate::{dom, images, paint, shell};
use graphlo_core::assist::line_at;
use graphlo_core::doc::*;
use graphlo_core::sync::follow;
use graphlo_core::tree::Page;
use leptos::html::Div;
use leptos::prelude::*;
use std::cell::RefCell;
use wasm_bindgen::{closure::Closure, JsCast};
use web_sys::{Element, HtmlElement, Node};

type Sel = (usize, usize);

/// Nothing in the list of pages is picked.
const NONE: usize = usize::MAX;

#[derive(Default)]
struct History {
    now: Option<(Doc, Sel)>,
    undo: Vec<(Doc, Sel)>,
    redo: Vec<(Doc, Sel)>,
    last: f64,
}

/// The list that opens when `@` is typed.
#[derive(Clone, PartialEq)]
struct Mention {
    /// The cell of the `@`, and the caret.
    from: usize,
    to: usize,
    query: String,
    x: f64,
    y: f64,
}

#[derive(Clone, PartialEq)]
enum Choice {
    Page(Page),
    New(String),
}

#[derive(Clone, Default, PartialEq)]
struct Active {
    kind: String,
    list: String,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    code: bool,
    align: String,
}

#[derive(Clone, Copy)]
pub struct Editor {
    app: App,
    root: NodeRef<Div>,
    history: StoredValue<RefCell<History>, LocalStorage>,
    mention: RwSignal<Option<Mention>>,
    pick: RwSignal<usize>,
    dismissed: RwSignal<Option<usize>>,
    active: RwSignal<Active>,
    /// Formatting picked up with "copy formatting".
    brush: StoredValue<Option<(Style, ParaStyle)>>,
    /// The next paste is text only.
    plain: StoredValue<bool>,
    menu: RwSignal<Option<TextMenu>>,
}

/// What was clicked with the right button, and where.
#[derive(Clone, PartialEq)]
struct TextMenu {
    x: i32,
    y: i32,
    /// The block, counted from 0.
    line: usize,
    sel: Sel,
    /// The key of an image that can be deleted.
    image: Option<String>,
}

impl Editor {
    pub fn new(app: App) -> Editor {
        Editor {
            app,
            root: NodeRef::new(),
            history: StoredValue::new_local(RefCell::default()),
            mention: RwSignal::new(None),
            pick: RwSignal::new(0),
            dismissed: RwSignal::new(None),
            active: RwSignal::new(Active::default()),
            brush: StoredValue::new(None),
            plain: StoredValue::new(false),
            menu: RwSignal::new(None),
        }
    }

    fn el(self) -> Option<HtmlElement> {
        self.root.get_untracked().map(|d| (*d).clone().unchecked_into())
    }
    fn with_history<T>(self, f: impl FnOnce(&mut History) -> T) -> T {
        self.history.with_value(|h| f(&mut h.borrow_mut()))
    }

    /// The document and selection as they are on screen.
    fn read(self) -> Option<(Doc, Sel)> {
        let el = self.el()?;
        let sel = dom::selection(&el);
        let (doc, found) = dom::read(&el, sel.as_ref().map_or(&[], |s| &s[..]));
        let sel = match found[..] {
            [Some(a), Some(b)] => (a, b),
            _ => self.with_history(|h| h.now.as_ref().map_or((0, 0), |n| n.1)),
        };
        let last = doc.cells().len().saturating_sub(1);
        Some((doc, (sel.0.min(last), sel.1.min(last))))
    }

    fn draw(self, doc: &Doc, sel: Option<Sel>) {
        let Some(el) = self.el() else { return };
        el.set_inner_html(&self.app.tree.with_untracked(|t| dom::render(doc, t, &self.app.book_id())));
        if let Some((a, b)) = sel {
            let _ = el.focus();
            dom::select(&el, a, b);
        }
        images::load(&el, move || self.renew_images());
        self.paint();
    }

    /// Shows the document that the app holds now.
    fn show(self, doc: Option<Doc>, fresh: bool) {
        let Some(el) = self.el() else { return };
        let Some(doc) = doc else {
            self.mention.set(None);
            el.set_inner_html("");
            self.with_history(|h| *h = History::default());
            return;
        };
        let focused = document().active_element().is_some_and(|a| a.is_same_node(Some(&el)));
        let sel = if fresh || !focused { None } else { self.read() }
            .map(|(old, (a, b))| (follow(&old, &doc, a), follow(&old, &doc, b)));
        self.draw(&doc, sel);
        self.with_history(|h| *h = History { now: Some((doc, sel.unwrap_or((0, 0)))), ..Default::default() });
        // Someone else's edit is no reason to close the list of pages.
        if sel.is_some() {
            self.watch_mention();
        } else {
            self.mention.set(None);
        }
    }

    /// Records a new state of the document. `step` starts a new undo step even
    /// in the middle of fast typing.
    fn commit(self, doc: Doc, sel: Sel, step: bool) {
        let time = js_sys::Date::now();
        self.with_history(|h| {
            if let Some(now) = h.now.take() {
                if now.0 != doc {
                    if step || time - h.last > 700.0 || h.undo.is_empty() {
                        h.undo.push(now);
                        if h.undo.len() > 200 {
                            h.undo.remove(0);
                        }
                    }
                    h.redo.clear();
                    h.last = if step { 0.0 } else { time };
                }
            }
            h.now = Some((doc.clone(), sel));
        });
        self.app.edited(doc);
    }

    fn travel(self, back: bool) {
        let state = self.with_history(|h| {
            let (from, to) = if back { (&mut h.undo, &mut h.redo) } else { (&mut h.redo, &mut h.undo) };
            let state = from.pop()?;
            to.extend(h.now.replace(state.clone()));
            h.last = 0.0;
            Some(state)
        });
        if let Some((doc, sel)) = state {
            if let Some((old, _)) = self.with_history(|h| if back { h.redo.last().cloned() } else { h.undo.last().cloned() }) {
                self.follow_images(&old, &doc);
            }
            self.draw(&doc, Some(sel));
            self.mention.set(None);
            self.app.edited(doc);
        }
    }

    /// Undo and redo take images away and bring them back, and mean it.
    fn follow_images(self, old: &Doc, new: &Doc) {
        let missing = |a: &Doc, b: &Doc| -> Vec<String> {
            let there: Vec<&String> = b.atoms().map(|a| &a.key).collect();
            a.atoms().filter(|a| a.can_move() && !there.contains(&&a.key)).map(|a| a.key.clone()).collect()
        };
        for key in missing(old, new) {
            self.app.let_go(&key, true);
        }
        for key in missing(new, old) {
            self.app.let_go(&key, false);
            if !self.app.has_image(&key) {
                self.app.supply(key);
            }
        }
    }

    /// An image was let go of. `moved` says whether it is at a new place, which
    /// the page on screen then shows already.
    fn dropped(self, moved: bool) {
        let Some(before) = self.app.document() else { return };
        let after = self.read().map(|r| r.0).filter(|d| moved && *d != before);
        let Some(after) = after else { return self.draw(&before, None) };
        let sel = self.with_history(|h| h.now.as_ref().map_or((0, 0), |n| n.1));
        self.commit(before.clone(), sel, false);
        let to = {
            let (old, new) = (before.cells(), after.cells());
            new.iter().zip(&old).position(|(a, b)| a != b).unwrap_or(0)
        };
        let at = after.cells()[to..].iter().position(Cell::can_move).map_or(to, |n| to + n);
        self.draw(&after, None);
        self.commit(after, (at + 1, at + 1), true);
    }

    pub fn remove_image(self, key: &str) {
        let Some((doc, sel)) = self.read() else { return };
        self.commit(doc.clone(), sel, false);
        self.app.let_go(key, true);
        let new = without(&doc, key);
        let at = follow(&doc, &new, sel.0);
        self.draw(&new, Some((at, at)));
        self.commit(new, (at, at), true);
    }

    /// Adds images from files, each on a line of its own after block `line` of
    /// the page as it is now.
    fn add_images(self, files: Vec<web_sys::Blob>, line: usize) {
        let app = self.app;
        let (Some(tab), Some((seen, _))) = (app.current.get_untracked(), self.read()) else { return };
        if files.is_empty() {
            return;
        }
        if app.backend.get_untracked() != Backend::Google {
            return app.status.set(Status::Problem("Connect Google Docs to add images.".into()));
        }
        leptos::task::spawn_local(async move {
            let (mut seen, mut line) = (seen, line);
            for file in files {
                let (blob, (w, h)) = match images::prepare(&file).await {
                    Ok(i) => i,
                    Err(e) => {
                        app.status.set(Status::Problem(e));
                        continue;
                    }
                };
                let key = format!("new-{:x}", (js_sys::Math::random() * 1e15) as u64);
                if images::keep(&key, blob).is_none() {
                    continue;
                }
                // As wide as the text at most.
                let scale = (624.0 / w as f64).min(1.0);
                let (w, h) = (w as f64 * scale, h as f64 * scale);
                let atom = Atom {
                    key: key.clone(),
                    label: "Image".into(),
                    len: 1,
                    image: Some(String::new()), // To come.
                    width: Some(w.round() as u32),
                    size: Some((w * 0.75, h * 0.75)),
                    ..Default::default()
                };
                let here = app.current.get_untracked().as_ref() == Some(&tab);
                let Some(now) = (if here { self.read().map(|r| r.0) } else { app.page_doc(&tab) }) else { return };
                let start = Doc { blocks: seen.blocks[..line.min(seen.blocks.len())].to_vec() }.cells().len();
                let mut at = line_at(&now, follow(&seen, &now, start)) - 1;
                let mut new = now.clone();
                let image = Para { style: ParaStyle::default(), inlines: vec![Inline::Atom(atom)] };
                match new.blocks.get_mut(at) {
                    Some(Block::Para(p)) if p.inlines.is_empty() => p.inlines = image.inlines,
                    _ => {
                        at += 1;
                        new.blocks.insert(at.min(new.blocks.len()), Block::Para(image));
                    }
                }
                if matches!(new.blocks.last(), Some(Block::Opaque(_))) {
                    new.blocks.push(Block::Para(Para::default()));
                }
                app.supply(key);
                if here {
                    self.commit(now, self.read().map_or((0, 0), |r| r.1), false);
                    let caret = Doc { blocks: new.blocks[..=at].to_vec() }.cells().len() - 1;
                    self.draw(&new, Some((caret, caret)));
                    self.commit(new.clone(), (caret, caret), true);
                } else {
                    app.put(tab.clone(), new.clone());
                }
                (seen, line) = (new, at);
            }
        });
    }

    /// The block at this height on the screen, counted from 0.
    fn line_near(self, y: f64) -> usize {
        let Some(el) = self.el() else { return 0 };
        let kids = el.children();
        let top = |i: u32| kids.item(i).map_or(f64::MAX, |k| k.get_bounding_client_rect().top());
        (0..kids.length()).take_while(|&i| top(i) <= y).last().unwrap_or(0) as usize
    }

    fn on_drop(self, ev: web_sys::DragEvent) {
        ev.prevent_default();
        let files = ev.data_transfer().and_then(|d| d.files());
        self.add_images(files.map_or(vec![], |f| images::blobs(&js_sys::Array::from(&f))), self.line_near(ev.client_y() as f64));
    }

    fn on_menu(self, ev: web_sys::MouseEvent) {
        // The browser's own menu has the spelling suggestions.
        if ev.shift_key() {
            return;
        }
        let Some((doc, sel)) = self.read() else { return };
        ev.prevent_default();
        let atom = ev
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .and_then(|t| t.closest("[data-atom]").ok().flatten())
            .and_then(|e| serde_json::from_str::<Atom>(&e.get_attribute("data-atom")?).ok());
        let line = self.line_near(ev.client_y() as f64).min(doc.blocks.len() - 1);
        let image = atom.filter(Atom::can_move).map(|a| a.key);
        self.menu.set(Some(TextMenu { x: ev.client_x(), y: ev.client_y(), line, sel, image }));
    }

    /// Changes the document through its cells. `f` gets the cells and the
    /// selection in order, and returns the new selection.
    fn change(self, f: impl FnOnce(&mut Vec<Cell>, Sel) -> Sel) {
        let Some((doc, (a, b))) = self.read() else { return };
        // Anything typed since the last commit is its own step.
        self.commit(doc.clone(), (a, b), false);
        let mut cells = doc.cells();
        let sel = f(&mut cells, (a.min(b), a.max(b)));
        let doc = Doc::from_cells(cells);
        self.draw(&doc, Some(sel));
        self.commit(doc, sel, true);
        self.look();
    }

    fn insert(self, new: Vec<Cell>) {
        self.change(|cells, (a, b)| {
            let n = new.len();
            replace(cells, a, b, new);
            (a + n, a + n)
        });
    }

    /// Turns a kind of formatting on, or off when all of the selection has it.
    fn restyle(self, has: fn(&Style) -> bool, set: fn(&mut Style, bool), command: &str) {
        let Some((_, (a, b))) = self.read() else { return };
        if a == b {
            // Nothing selected: the browser remembers it for the next letter.
            if !command.is_empty() {
                let doc: web_sys::HtmlDocument = document().unchecked_into();
                let _ = doc.exec_command(command);
                self.look();
            }
            return;
        }
        self.change(|cells, (a, b)| {
            let all = cells[a..b].iter().all(|c| if let Cell::Ch(_, s) = c { has(s) } else { true });
            for c in &mut cells[a..b] {
                if let Cell::Ch(_, s) = c {
                    set(s, !all);
                }
            }
            (a, b)
        });
    }
    fn bold(self) {
        self.restyle(|s| s.bold, |s, on| s.bold = on, "bold");
    }
    fn italic(self) {
        self.restyle(|s| s.italic, |s, on| s.italic = on, "italic");
    }
    fn underline(self) {
        self.restyle(|s| s.underline, |s, on| s.underline = on, "underline");
    }
    fn strike(self) {
        self.restyle(|s| s.strike, |s, on| s.strike = on, "strikeThrough");
    }
    fn code(self) {
        self.restyle(|s| s.code, |s, on| s.code = on, "");
    }

    /// Sets the style of the selected text, but leaves links as links.
    fn dress(self, style: Style) {
        self.change(|cells, (a, b)| {
            for c in &mut cells[a..b] {
                if let Cell::Ch(_, s) = c {
                    *s = Style { link: s.link.take(), ..style.clone() }.normalized();
                }
            }
            (a, b)
        });
    }

    /// Does what a combination of keys stands for in Google Docs. Returns
    /// whether there was anything to do.
    fn shortcut(self, p: &Press) -> bool {
        let kind = |k: ParaKind| self.paragraphs(|s| s.kind = k);
        let align = |a: Align| self.paragraphs(|s| s.align = if s.align == a { Align::Start } else { a });
        match p.combo().as_str() {
            "ctrl b" => self.bold(),
            "ctrl i" => self.italic(),
            "ctrl u" => self.underline(),
            "alt shift 5" => self.strike(),
            "ctrl e" => self.code(),
            "ctrl ." => {
                let set = |s: &mut Style, on| s.script = if on { Script::Super } else { Script::None };
                self.restyle(|s| s.script == Script::Super, set, "superscript");
            }
            "ctrl ," => {
                let set = |s: &mut Style, on| s.script = if on { Script::Sub } else { Script::None };
                self.restyle(|s| s.script == Script::Sub, set, "subscript");
            }
            "ctrl shift k" => self.restyle(|s| s.caps, |s, on| s.caps = on, ""),
            "ctrl \\" | "ctrl space" => self.dress(Style::default()),
            "ctrl alt c" => {
                let found = self.read().and_then(|(doc, (a, b))| {
                    let (cells, at) = (doc.cells(), a.min(b));
                    let near = if a == b { at.saturating_sub(1) } else { at };
                    let style = if let Cell::Ch(_, s) = &cells[near] { s.clone() } else { Style::default() };
                    let end = cells[at..].iter().find_map(|c| if let Cell::Nl(s) = c { Some(*s) } else { None })?;
                    Some((Style { link: None, ..style }, end))
                });
                self.brush.set_value(found);
            }
            "ctrl alt v" => {
                if let Some((text, para)) = self.brush.get_value() {
                    if self.read().is_some_and(|(_, (a, b))| a == b) {
                        self.paragraphs(|s| *s = para);
                    } else {
                        self.dress(text);
                    }
                }
            }
            "ctrl z" => self.travel(true),
            "ctrl shift z" | "ctrl y" => self.travel(false),
            "ctrl k" => self.ask_link(),
            "alt enter" => {
                let link = self.read().and_then(|(doc, (_, at))| {
                    let cells = doc.cells();
                    let near = [Some(at), at.checked_sub(1)];
                    near.into_iter().flatten().find_map(|i| match cells.get(i)? {
                        Cell::Ch(_, s) => s.link.clone(),
                        Cell::Atom(a) => a.link.clone(),
                        _ => None,
                    })
                });
                if let Some(l) = link {
                    go_to(self.app, &l);
                }
            }
            "ctrl alt 0" => kind(ParaKind::Normal),
            // Docs has these with Alt as well. Without it they are free here.
            c if c.strip_prefix("ctrl alt ").or(c.strip_prefix("ctrl ")).is_some_and(is_level) => {
                kind(ParaKind::Heading(c.as_bytes()[c.len() - 1] - b'0'))
            }
            "ctrl shift l" => self.paragraphs(|s| s.align = Align::Start),
            "ctrl shift e" => align(Align::Center),
            "ctrl shift r" => align(Align::End),
            "ctrl shift j" => align(Align::Justify),
            "ctrl shift 7" => self.set_list(ListKind::Number),
            "ctrl shift 8" => self.set_list(ListKind::Bullet),
            "ctrl shift 9" => self.set_list(ListKind::Check),
            "ctrl ]" => self.indent(false),
            "ctrl [" => self.indent(true),
            "ctrl shift arrowup" => self.shift(true),
            "ctrl shift arrowdown" => self.shift(false),
            "ctrl alt m" => self.note(),
            "ctrl shift v" => {
                self.plain.set_value(true);
                return false; // The browser pastes.
            }
            "ctrl v" => {
                self.plain.set_value(false);
                return false;
            }
            _ => return false,
        }
        true
    }

    fn indent(self, up: bool) {
        self.paragraphs(|s| {
            if let Some((_, l)) = &mut s.list {
                *l = if up { l.saturating_sub(1) } else { (*l + 1).min(8) };
            }
        });
    }

    /// Moves the selected paragraphs past the one above or below.
    fn shift(self, up: bool) {
        let Some((doc, (a, b))) = self.read() else { return };
        let (a, b) = (a.min(b), a.max(b));
        let (first, last) = (line_at(&doc, a) - 1, line_at(&doc, b) - 1);
        let other = if up { first.checked_sub(1) } else { Some(last + 1).filter(|&i| i < doc.blocks.len()) };
        let Some(other) = other else { return };
        // Google Docs has no way to move a table, but text can go around one. A
        // doc cannot end with one.
        let fixed = |b: &Block| {
            let mut cells = vec![];
            b.cells(&mut cells);
            cells.iter().any(|c| c.is_protected() && !c.can_move())
        };
        let ends_badly = up && last + 1 == doc.blocks.len() && matches!(doc.blocks[other], Block::Opaque(_));
        if ends_badly || fixed(&doc.blocks[other]) && doc.blocks[first..=last].iter().any(fixed) {
            return;
        }
        self.commit(doc.clone(), (a, b), false);
        let mut moved = doc;
        let block = moved.blocks.remove(other);
        let mut cells = vec![];
        block.cells(&mut cells);
        moved.blocks.insert(if up { last } else { first }, block);
        let by = |i: usize| if up { i - cells.len() } else { i + cells.len() };
        let sel = (by(a), by(b));
        self.draw(&moved, Some(sel));
        self.commit(moved, sel, true);
    }

    pub fn ask_link(self) {
        // The dialog takes the focus, so note the selection first.
        if let Some((doc, mut sel)) = self.read() {
            if sel.0 == sel.1 {
                // In a link, it is about all of that link.
                let cells = doc.cells();
                let link = |i: usize| match cells.get(i) {
                    Some(Cell::Ch(_, s)) => s.link.clone(),
                    _ => None,
                };
                let at = if link(sel.0).is_some() { sel.0 } else { sel.0.saturating_sub(1) };
                if let Some(url) = link(at) {
                    let same = |i: &usize| link(*i).as_ref() == Some(&url);
                    sel = (
                        (0..=at).rev().take_while(same).last().unwrap_or(at),
                        (at..cells.len()).take_while(same).last().unwrap_or(at) + 1,
                    );
                    self.select(sel.0, sel.1);
                }
            }
            self.commit(doc, sel, false);
        }
        self.app.dialog.set(Dialog::Link);
    }

    /// The link on what is selected.
    pub fn link_here(self) -> Option<String> {
        let (doc, (a, b)) = self.with_history(|h| h.now.clone())?;
        doc.cells().get(a.min(b)..a.max(b))?.iter().find_map(|c| if let Cell::Ch(_, s) = c { s.link.clone() } else { None })
    }

    /// Starts a comment on the selection, or on the paragraph.
    pub fn note(self) {
        let app = self.app;
        let Some(tab) = app.current.get_untracked() else { return };
        app.side.set(Some(Side::Comments));
        let Some((doc, (a, b))) = self.read() else { return };
        let (cells, (mut a, mut b)) = (doc.cells(), (a.min(b), a.max(b)));
        if a == b {
            a = para_start(&cells, a);
            b = cells[b..].iter().position(|c| c.is_nl() || c.is_opaque()).map_or(cells.len(), |n| b + n);
        }
        if a < b {
            app.noting.set(Some(Picked { tab, from: a, to: b, text: plain(&cells[a..b]), doc }));
        }
    }

    /// Selects the whole list item, or its neighbours at the same level too.
    pub fn select_list(self, all: bool) {
        let (Some((doc, (at, _))), Some(el)) = (self.read(), self.el()) else { return };
        let here = line_at(&doc, at) - 1;
        let list = |i: usize| match doc.blocks.get(i) {
            Some(Block::Para(p)) => p.style.list,
            _ => None,
        };
        let Some(mine) = list(here) else { return };
        let (mut first, mut last) = (here, here);
        while all && first > 0 && list(first - 1) == Some(mine) {
            first -= 1;
        }
        while all && list(last + 1) == Some(mine) {
            last += 1;
        }
        let size = |n: usize| Doc { blocks: doc.blocks[..n].to_vec() }.cells().len();
        dom::select(&el, size(first), size(last + 1) - 1);
    }
    pub fn select_none(self) {
        if let (Some((_, (_, at))), Some(el)) = (self.read(), self.el()) {
            dom::select(&el, at, at);
        }
    }

    /// Remembers what is selected, for the chat, and which comment is here.
    fn pick_up(self) {
        let app = self.app;
        let (Some(tab), Some((doc, (a, b)))) = (app.current.get_untracked(), self.read()) else { return };
        let (a, b) = (a.min(b), a.max(b));
        if a == b {
            let here = app.comments.with_untracked(|all| {
                let on = |c: &&_| app.place_of(c).is_some_and(|(t, from, to)| t == tab && (from..=to).contains(&a));
                all.iter().filter(|c| !c.resolved).find(on).map(|c| c.id.clone())
            });
            app.comment.set(here);
        }
        // An image by itself says nothing to a chat.
        let words = doc.cells()[a..b].iter().any(|c| matches!(c, Cell::Ch(..)));
        let picked = words.then(|| Picked { tab, from: a, to: b, text: plain(&doc.cells()[a..b]), doc });
        if app.picked.with_untracked(|p| *p != picked) {
            app.picked.set(picked);
        }
    }

    /// Lights up the comments and the picked text.
    fn paint(self) {
        let (Some(el), Some(tab)) = (self.el(), self.app.current.get_untracked()) else { return };
        let mut marks = [vec![], vec![]];
        let active = self.app.comment.get_untracked();
        self.app.comments.with_untracked(|all| {
            for c in all.iter().filter(|c| !c.resolved || active.as_ref() == Some(&c.id)) {
                if let Some((_, from, to)) = self.app.place_of(c).filter(|p| p.0 == tab) {
                    marks[(active.as_ref() == Some(&c.id)) as usize].extend(dom::range(&el, from, to));
                }
            }
        });
        let [rest, one] = marks;
        paint::mark("comment", rest);
        paint::mark("comment-here", one);
    }

    pub fn mark(self, name: &str, places: &[Sel]) {
        if let Some(el) = self.el() {
            paint::mark(name, places.iter().filter_map(|&(a, b)| dom::range(&el, a, b)));
        }
    }
    pub fn reveal(self, from: usize, to: usize) {
        if let Some(r) = self.el().and_then(|el| dom::range(&el, from, to)) {
            paint::reveal(&r);
        }
    }
    pub fn select(self, from: usize, to: usize) {
        if let Some(el) = self.el() {
            let _ = el.focus();
            dom::select(&el, from, to);
        }
    }

    /// Puts a changed page on screen, as one step that can be undone.
    pub fn accept(self, new: Doc) {
        let Some((old, sel)) = self.read() else { return };
        self.commit(old.clone(), sel, false);
        let sel = (follow(&old, &new, sel.0), follow(&old, &new, sel.1));
        self.draw(&new, None);
        self.commit(new, sel, true);
    }

    /// Replaces pieces of text, given in order, keeping their formatting.
    pub fn replace(self, places: &[Sel], with: &str) {
        self.change(|cells, _| {
            for &(a, b) in places.iter().rev() {
                let style = if let Cell::Ch(_, s) = &cells[a] { s.clone() } else { Style::default() };
                let new = with.chars().map(|c| Cell::Ch(c, style.clone())).collect();
                replace(cells, a, b, new);
            }
            let end = places.first().map_or(0, |p| p.0 + with.chars().count());
            (end, end)
        });
    }

    /// Gets new addresses for the images and draws the page again.
    async fn renew_images(self) -> bool {
        let renewed = self.app.renew_images().await;
        if let Some(doc) = self.app.document().filter(|_| renewed) {
            let focused = self
                .el()
                .is_some_and(|el| document().active_element().is_some_and(|a| a.is_same_node(Some(&el))));
            let sel = if focused { self.read().map(|r| r.1) } else { None };
            self.draw(&doc, sel);
        }
        renewed
    }

    fn paragraphs(self, f: impl Fn(&mut ParaStyle)) {
        self.change(|cells, (a, b)| {
            // A selection that ends at the start of a paragraph leaves it out.
            let end = if b > a && cells[b - 1].is_nl() { b - 1 } else { b };
            for i in touched(cells, a, end) {
                if let Cell::Nl(s) = &mut cells[i] {
                    f(s);
                }
            }
            (a, b)
        });
    }

    fn set_list(self, kind: ListKind) {
        let on = self.read().is_some_and(|(doc, (a, b))| {
            let cells = doc.cells();
            touched(&cells, a.min(b), a.max(b))
                .iter()
                .all(|&i| matches!(cells[i], Cell::Nl(s) if s.list.is_some_and(|l| l.0 == kind)))
        });
        self.paragraphs(|s| s.list = (!on).then(|| (kind, s.list.map_or(0, |l| l.1))));
    }

    /// Puts a link on the selection, or takes it off. With nothing selected the
    /// address itself is inserted.
    pub fn set_link(self, url: Option<String>) {
        self.change(|cells, (a, b)| {
            if a == b {
                let Some(url) = url else { return (a, b) };
                let new = link_cells(&url, &url);
                let n = new.len();
                cells.splice(a..a, new);
                return (a + n, a + n);
            }
            for c in &mut cells[a..b] {
                if let Cell::Ch(_, s) = c {
                    s.link = url.clone();
                    *s = std::mem::take(s).normalized();
                }
            }
            (a, b)
        });
    }

    pub fn focus_start(self) {
        if let Some(el) = self.el() {
            let _ = el.focus();
            dom::select(&el, 0, 0);
        }
    }

    // ---- Events ----

    fn on_input(self, ev: web_sys::Event) {
        let Some(el) = self.el() else { return };
        // The browser keeps looks alive with inline styles when it joins
        // paragraphs. Docs would not know about those.
        if let Ok(list) = el.query_selector_all("[style]") {
            for i in 0..list.length() {
                if let Some(e) = list.item(i).and_then(|n| n.dyn_into::<Element>().ok()) {
                    let _ = e.remove_attribute("style");
                }
            }
        }
        let ev: web_sys::InputEvent = ev.unchecked_into();
        let Some((doc, sel)) = self.read() else { return };
        if el.first_element_child().is_none() {
            self.draw(&doc, Some((0, 0)));
        }
        let kind = ev.input_type();
        self.commit(doc.clone(), sel, kind != "insertText" && kind != "deleteContentBackward");
        if ev.is_composing() {
            return;
        }
        if kind == "insertParagraph" {
            self.after_enter(&doc, sel.1);
        } else if kind == "insertText" && ev.data().as_deref() == Some(" ") {
            self.shorthand(&doc, sel.1);
        }
        self.watch_mention();
    }

    /// A heading ends with its line.
    fn after_enter(self, doc: &Doc, caret: usize) {
        let cells = doc.cells();
        if let Some(Cell::Nl(s)) = cells.get(caret) {
            let empty = caret == 0 || !matches!(cells[caret - 1], Cell::Ch(..) | Cell::Atom(_));
            if empty && s.kind != ParaKind::Normal {
                self.paragraphs(|s| s.kind = ParaKind::Normal);
            }
        }
    }

    /// `# `, `- `, `1. ` and `[] ` at the start of a line.
    fn shorthand(self, doc: &Doc, caret: usize) {
        let cells = doc.cells();
        let start = para_start(&cells, caret);
        let typed: String =
            cells[start..caret].iter().map_while(|c| if let Cell::Ch(c, _) = c { Some(*c) } else { None }).collect();
        let Some(&Cell::Nl(now)) = cells[caret..].iter().find(|c| c.is_nl()) else { return };
        let list = |k| ParaStyle { list: Some((k, 0)), ..now };
        let heading = |n| ParaStyle { kind: ParaKind::Heading(n), list: None, ..now };
        let style = match typed.trim_end_matches(' ') {
            "#" => heading(1),
            "##" => heading(2),
            "###" => heading(3),
            "-" | "*" if now.list.is_none() => list(ListKind::Bullet),
            "1." if now.list.is_none() => list(ListKind::Number),
            "[]" => list(ListKind::Check),
            _ => return,
        };
        self.change(|cells, _| {
            cells.drain(start..caret);
            for i in touched(cells, start, start) {
                cells[i] = Cell::Nl(style);
            }
            (start, start)
        });
    }

    fn watch_mention(self) {
        let found = self.read().filter(|(_, (a, b))| a == b).and_then(|(doc, (_, at))| {
            let cells = doc.cells();
            let start = para_start(&cells, at);
            // Not `chars()` of a string: positions here are cells.
            let text: Vec<Option<char>> = cells[start..at]
                .iter()
                .map(|c| match c {
                    Cell::Ch(c, s) if s.link.is_none() && !s.code => Some(*c),
                    _ => None,
                })
                .collect();
            let opens = |i: usize| {
                let free = i == 0 || text[i - 1].is_none_or(|c| c.is_whitespace() || "([\"'".contains(c));
                if text[i] == Some('@') && free {
                    Some(1)
                } else if text[i] == Some('[') && text.get(i + 1) == Some(&Some('[')) {
                    Some(2)
                } else {
                    None
                }
            };
            let (i, skip) = (0..text.len()).rev().find_map(|i| opens(i).map(|n| (i, n)))?;
            let query: Option<String> = text[i + skip..].iter().copied().collect();
            let query = query.filter(|q| q.len() <= 40 && !q.starts_with(' ') && !q.ends_with("  "))?;
            Some((start + i, at, query))
        });
        let Some((from, to, query)) = found else {
            self.dismissed.set(None);
            return self.mention.set(None);
        };
        if self.dismissed.get_untracked() == Some(from) {
            return self.mention.set(None);
        }
        // "[[Title]]", typed out in full.
        if let Some(name) = query.strip_suffix("]]") {
            let page = self.app.matching(name).into_iter().find(|p| p.title.eq_ignore_ascii_case(name.trim()));
            self.mention.set(Some(Mention { from, to, query: String::new(), x: 0.0, y: 0.0 }));
            return match page {
                Some(p) => self.choose(Choice::Page(p)),
                None => self.mention.set(None),
            };
        }
        // Words after an @ that match no page are probably just words: offer to
        // make a page of them, but leave Enter alone.
        let words = query.contains(' ') && self.app.matching(&query).is_empty();
        let Some(rect) = self.el().and_then(|el| dom::caret_range(&el, from + 1)).map(|r| r.get_bounding_client_rect())
        else {
            return;
        };
        if self.mention.with_untracked(|m| m.as_ref().is_none_or(|m| m.query != query)) {
            self.pick.set(if words { NONE } else { 0 });
        }
        self.mention.set(Some(Mention { from, to, query, x: rect.left(), y: rect.bottom() }));
    }

    fn choices(self) -> Vec<Choice> {
        let Some(m) = self.mention.get() else { return vec![] };
        let here = self.app.current.get();
        let mut out: Vec<Choice> = self
            .app
            .matching(&m.query)
            .into_iter()
            .filter(|p| Some(&p.id) != here.as_ref())
            .take(7)
            .map(Choice::Page)
            .collect();
        let name = m.query.trim();
        let exact = |c: &Choice| matches!(c, Choice::Page(p) if p.title.eq_ignore_ascii_case(name));
        if !name.is_empty() && !out.iter().any(exact) {
            out.push(Choice::New(name.into()));
        }
        out
    }

    fn choose(self, c: Choice) {
        let Some(m) = self.mention.get_untracked() else { return };
        self.mention.set(None);
        let refer = move |p: &Page| {
            let mut new = link_cells(&p.title, &tab_link(&p.id));
            new.push(Cell::Ch(' ', Style::default()));
            self.change(|cells, sel| {
                // Making a page takes a moment, and the text may have moved.
                let Some(from) = typed(cells, &m) else { return sel };
                let end = from + new.len();
                cells.splice(from..from + (m.to - m.from), new);
                (end, end)
            });
        };
        match c {
            Choice::Page(p) => refer(&p),
            Choice::New(title) => {
                let here = self.app.current.get_untracked();
                self.app.create(title, here.clone(), move |p| {
                    if self.app.current.get_untracked() == here {
                        refer(&p);
                    }
                });
            }
        }
    }

    fn on_key(self, ev: web_sys::KeyboardEvent) {
        let key = ev.key();
        if self.mention.with_untracked(Option::is_some) {
            let choices = untrack(|| self.choices());
            let n = choices.len().max(1);
            let at = Some(self.pick.get_untracked()).filter(|&p| p != NONE).map(|p| p.min(n - 1));
            match key.as_str() {
                "ArrowDown" => self.pick.set(at.map_or(0, |a| (a + 1) % n)),
                "ArrowUp" => self.pick.set(at.map_or(n - 1, |a| (a + n - 1) % n)),
                "Enter" | "Tab" if at.is_some_and(|a| a < choices.len()) => self.choose(choices[at.unwrap_or(0)].clone()),
                "Enter" => return self.mention.set(None),
                "Escape" => {
                    self.dismissed.set(self.mention.with_untracked(|m| m.as_ref().map(|m| m.from)));
                    self.mention.set(None);
                }
                _ => return,
            }
            ev.prevent_default();
            ev.stop_propagation();
            return;
        }
        if self.shortcut(&Press::of(&ev)) {
            return ev.prevent_default();
        }
        if ev.ctrl_key() || ev.meta_key() || ev.alt_key() {
            return;
        }
        if matches!(key.as_str(), "Backspace" | "Delete") {
            // Only an image that is selected by itself: a stray key next to one
            // should not take it.
            let image = self.read().and_then(|(doc, (a, b))| match &doc.cells().get(a.min(b)..a.max(b))? {
                [Cell::Atom(a)] if a.can_move() => Some(a.key.clone()),
                _ => None,
            });
            if let Some(key) = image {
                ev.prevent_default();
                return self.remove_image(&key);
            }
        }
        if !matches!(key.as_str(), "Tab" | "Enter" | "Backspace") || ev.shift_key() && key != "Tab" {
            return;
        }
        let Some((doc, (a, b))) = self.read() else { return };
        let cells = doc.cells();
        let paras = touched(&cells, a.min(b), a.max(b));
        let Some(Cell::Nl(style)) = paras.first().map(|&i| cells[i].clone()) else { return };
        let at_start = a == b && para_start(&cells, a) == a;
        match key.as_str() {
            "Tab" => {
                let up = ev.shift_key();
                if style.list.is_some() {
                    self.paragraphs(|s| {
                        if let Some((_, l)) = &mut s.list {
                            *l = if up { l.saturating_sub(1) } else { (*l + 1).min(8) };
                        }
                    });
                } else if up {
                    return; // Lets the keyboard leave the editor.
                } else {
                    self.insert(vec![Cell::Ch('\t', Style::default())]);
                }
            }
            "Enter" if at_start && cells[a].is_nl() && style.list.is_some() => {
                self.paragraphs(|s| {
                    s.list = match s.list {
                        Some((k, l)) if l > 0 => Some((k, l - 1)),
                        _ => None,
                    }
                });
            }
            "Backspace" if at_start && style != ParaStyle::default() => {
                self.paragraphs(|s| {
                    if s.list.take().is_none() && std::mem::take(&mut s.kind) == ParaKind::Normal {
                        s.align = Align::Start;
                    }
                });
            }
            _ => return,
        }
        ev.prevent_default();
    }

    fn on_paste(self, ev: web_sys::Event) {
        ev.prevent_default();
        let ev: web_sys::ClipboardEvent = ev.unchecked_into();
        let Some(data) = ev.clipboard_data() else { return };
        let text = data.get_data("text/plain").unwrap_or_default();
        let files = data.files().map_or(vec![], |f| images::blobs(&js_sys::Array::from(&f)));
        if text.is_empty() && !files.is_empty() {
            let line = self.read().map_or(0, |(doc, (_, at))| line_at(&doc, at) - 1);
            return self.add_images(files, line);
        }
        let url = text.trim();
        if !self.plain.get_value() && !url.contains(char::is_whitespace) && url.starts_with("http") {
            // A link to a page becomes a reference that shows its title.
            let page = tab_id(url, &self.app.book_id())
                .and_then(|id| self.app.tree.with_untracked(|t| t.get(id).cloned()));
            if let Some(p) = page {
                return self.insert(link_cells(&p.title, &tab_link(&p.id)));
            }
            if self.read().is_some_and(|(_, (a, b))| a != b) {
                return self.set_link(Some(url.into()));
            }
            return self.insert(link_cells(url, url));
        }
        let plain = self.plain.get_value();
        self.plain.set_value(false);
        let html = if plain { String::new() } else { data.get_data("text/html").unwrap_or_default() };
        let doc = dom::from_html(&html, move |l| {
            let book = self.app.book_id();
            l.starts_with('#')
                && tab_id(l, &book).is_some_and(|id| self.app.tree.with_untracked(|t| t.get(id).is_some()))
        }).unwrap_or_else(|| Doc {
            blocks: text
                .replace("\r\n", "\n")
                .split('\n')
                .map(|l| Block::Para(Para::text(ParaStyle::default(), l)))
                .collect(),
        });
        let mut new = doc.cells();
        if doc.blocks.len() == 1 && matches!(new.last(), Some(Cell::Nl(s)) if *s == ParaStyle::default()) {
            new.pop(); // Part of a line stays in the line.
        }
        self.insert(new);
    }

    fn on_click(self, ev: web_sys::MouseEvent) {
        let Some(t) = ev.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
        let Ok(Some(l)) = t.closest("a[href], [data-url]") else { return };
        ev.prevent_default();
        // Dragging a selection over a link is not a click on it.
        let selecting = window().get_selection().ok().flatten().is_some_and(|s| !s.is_collapsed());
        let Some(url) = l.get_attribute("href").or_else(|| l.get_attribute("data-url")) else { return };
        if !selecting {
            go_to(self.app, &url);
        }
    }

    /// Lights up the toolbar for wherever the caret is.
    fn look(self) {
        let Some(el) = self.el() else { return };
        let Some([_, (node, _)]) = dom::selection(&el) else { return };
        let mut a = Active::default();
        let mut at: Option<Node> = Some(node);
        while let Some(n) = at.filter(|n| !n.is_same_node(Some(&el))) {
            match n.node_name().as_str() {
                "B" | "STRONG" => a.bold = true,
                "I" | "EM" => a.italic = true,
                "U" => a.underline = true,
                "S" | "STRIKE" => a.strike = true,
                "CODE" => a.code = true,
                _ => {}
            }
            if let Some(e) = n.dyn_ref::<Element>().filter(|e| e.class_name() == "b") {
                a.kind = e.get_attribute("data-kind").unwrap_or_default();
                a.list = e.get_attribute("data-list").unwrap_or_default();
                a.align = e.get_attribute("data-align").unwrap_or("start".into());
            }
            at = n.parent_node();
        }
        if self.active.with_untracked(|x| *x != a) {
            self.active.set(a);
        }
    }
}

pub fn go_to(app: App, url: &str) {
    let book = app.book_id();
    match tab_id(url, &book).filter(|id| app.tree.with_untracked(|t| t.get(id).is_some())) {
        Some(id) => app.open(id),
        // The rest of what is inside a doc only Google Docs can show.
        None if url.starts_with('#') => shell::open_url(&doc_url(&book)),
        None => shell::open_url(url),
    }
}

fn link_cells(text: &str, url: &str) -> Vec<Cell> {
    let style = Style { link: Some(url.into()), ..Default::default() };
    text.chars().map(|c| Cell::Ch(c, style.clone())).collect()
}

/// Where the `@name` that `m` is about is now: the nearest one to where it was.
fn typed(cells: &[Cell], m: &Mention) -> Option<usize> {
    let len = m.to - m.from;
    let same = |at: usize| {
        let text: Option<String> = cells[at..at + len]
            .iter()
            .map(|c| if let Cell::Ch(c, _) = c { Some(*c) } else { None })
            .collect();
        text.is_some_and(|t| t == format!("@{}", m.query) || t == format!("[[{}", m.query) || t.ends_with("]]"))
    };
    (0..(cells.len() + 1).saturating_sub(len)).filter(|&i| same(i)).min_by_key(|i| i.abs_diff(m.from))
}

fn is_level(s: &str) -> bool {
    matches!(s.as_bytes(), [b'1'..=b'6'])
}

fn plain(cells: &[Cell]) -> String {
    let c = |c: &Cell| match c {
        Cell::Ch('\u{b}', _) | Cell::Nl(_) => "\n".to_string(),
        Cell::Ch(c, _) => c.to_string(),
        Cell::Atom(a) => a.label.clone(),
        Cell::Opaque(o) => o.label.clone(),
    };
    cells.iter().map(c).collect::<String>().trim().to_string()
}

/// Replaces a range, but never the images and tables in it.
fn replace(cells: &mut Vec<Cell>, a: usize, b: usize, new: Vec<Cell>) {
    let kept: Vec<Cell> = cells[a..b].iter().filter(|c| c.is_protected()).cloned().collect();
    cells.splice(a..b, new.into_iter().chain(kept));
}

fn para_start(cells: &[Cell], at: usize) -> usize {
    cells[..at].iter().rposition(|c| c.is_nl() || c.is_opaque()).map_or(0, |i| i + 1)
}

/// The ends of the paragraphs that a selection touches.
fn touched(cells: &[Cell], a: usize, b: usize) -> Vec<usize> {
    let mut out: Vec<usize> = (a..b).filter(|&i| cells[i].is_nl()).collect();
    if let Some(i) = (b..cells.len()).find(|&i| cells[i].is_nl() || cells[i].is_opaque()) {
        if cells[i].is_nl() {
            out.push(i);
        }
    }
    out
}

#[component]
pub fn EditorView(editor: Editor) -> impl IntoView {
    let app = editor.app;
    let root = editor.root;
    let shown = StoredValue::new(None::<String>);

    Effect::new(move || {
        app.redraw.track();
        let id = app.current.get();
        if root.get().is_none() {
            return;
        }
        let doc = app.document();
        let fresh = shown.get_value() != id;
        shown.set_value(doc.is_some().then_some(id).flatten());
        editor.show(doc, fresh);
    });
    Effect::new(move || {
        app.comments.track();
        app.comment.track();
        editor.paint();
    });
    Effect::new(move || {
        app.redraw.track();
        let here = app.current.get();
        let Some((_, from, to)) = app.jump.get().filter(|j| Some(&j.0) == here.as_ref()) else { return };
        // After the effect above has drawn the page.
        request_animation_frame(move || {
            if app.document().is_some() {
                editor.reveal(from, to);
                app.jump.set(None);
            }
        });
    });

    app.on_touch(Callback::new(move |(key, change): (String, Touch)| {
        if let Some(el) = editor.el() {
            dom::touch(&el, &key, &*change);
        }
        editor.with_history(|h| {
            for (doc, _) in h.now.iter_mut().chain(&mut h.undo).chain(&mut h.redo) {
                doc.atoms_mut().filter(|a| a.key == key).for_each(|a| change(a));
            }
        });
    }));
    Effect::new(move || {
        if let Some(el) = root.get() {
            let picked = move |n: Node| {
                if let (Some(el), Ok(r), Ok(Some(s))) = (editor.el(), document().create_range(), window().get_selection()) {
                    let _ = el.focus();
                    let _ = r.select_node(&n);
                    let _ = s.set_base_and_extent(&r.start_container().unwrap(), r.start_offset().unwrap_or(0), &r.end_container().unwrap(), r.end_offset().unwrap_or(0));
                }
            };
            paint::drag_images(&el, move |moved| editor.dropped(moved), picked);
        }
    });

    let on_select = Closure::<dyn Fn()>::new(move || editor.look());
    let _ = document().add_event_listener_with_callback("selectionchange", on_select.as_ref().unchecked_ref());
    let on_select = StoredValue::new_local(on_select);
    on_cleanup(move || {
        on_select.with_value(|c| {
            let _ = document().remove_event_listener_with_callback("selectionchange", c.as_ref().unchecked_ref());
        })
    });

    view! {
        <div
            node_ref=root
            class="editor"
            contenteditable="true"
            role="textbox"
            aria-multiline="true"
            aria-label="Page text"
            spellcheck="true"
            on:input=move |ev| editor.on_input(ev)
            on:keydown=move |ev| editor.on_key(ev)
            on:paste=move |ev| editor.on_paste(ev.into())
            on:dragover=move |ev| ev.prevent_default()
            on:drop=move |ev| editor.on_drop(ev)
            on:contextmenu=move |ev| editor.on_menu(ev)
            on:click=move |ev| editor.on_click(ev)
            on:mouseup=move |_| editor.pick_up()
            on:keyup=move |_| editor.pick_up()
            on:blur=move |_| editor.mention.set(None)
        ></div>
        {move || editor.menu.get().map(|m| view! { <TextMenuView editor m /> })}
        <Show when=move || editor.mention.with(Option::is_some)>
            <div
                class="mention"
                role="listbox"
                aria-label="Pages"
                style=move || {
                    let (x, y) = editor.mention.with(|m| m.as_ref().map_or((0.0, 0.0), |m| (m.x, m.y)));
                    format!("left:min({x}px, 100vw - 300px);top:min({}px, 100vh - 330px)", y + 6.0)
                }
            >
                {move || {
                    let list = editor.choices();
                    if list.is_empty() {
                        return view! { <p class="hint">"Type the name of a page"</p> }.into_any();
                    }
                    let last = list.len() - 1;
                    list.into_iter()
                        .enumerate()
                        .map(|(i, c)| {
                            let label = match &c {
                                Choice::Page(p) => p.title.clone(),
                                Choice::New(t) => format!("Create “{t}”"),
                            };
                            let under = match &c {
                                Choice::Page(p) => path(app, &p.id),
                                Choice::New(_) => "New page inside this one".into(),
                            };
                            view! {
                                <button
                                    role="option"
                                    aria-selected=move || (editor.pick.get() == i || i == last && (i..NONE).contains(&editor.pick.get())).to_string()
                                    // Keeps the caret where it is.
                                    on:mousedown=move |ev| {
                                        ev.prevent_default();
                                        editor.choose(c.clone());
                                    }
                                >
                                    <span>{label}</span>
                                    <small>{under}</small>
                                </button>
                            }
                        })
                        .collect_view()
                        .into_any()
                }}
            </div>
        </Show>
    }
}

#[component]
fn TextMenuView(editor: Editor, m: TextMenu) -> impl IntoView {
    let app = editor.app;
    let google = app.backend.get_untracked() == Backend::Google;
    let (line, (a, b)) = (m.line, m.sel);
    let item = move |label: &'static str, key: &'static str, off: bool, run: Box<dyn Fn()>| {
        view! {
            <button
                role="menuitem"
                disabled=off
                on:click=move |_| {
                    editor.menu.set(None);
                    editor.select(a, b); // The menu had the focus.
                    run();
                }
            >
                <span>{label}</span>
                <kbd>{key}</kbd>
            </button>
        }
    };
    let paste = move || {
        leptos::task::spawn_local(async move {
            let Some(el) = editor.el() else { return };
            if paint::paste(&el).await.is_err() {
                app.status.set(Status::Problem("Graphlo may not read the clipboard. Press Ctrl+V to paste.".into()));
            }
        })
    };
    view! {
        <MenuBox x=m.x y=m.y label="Text" close=Callback::new(move |_| editor.menu.set(None))>
            {item("Cut", "Ctrl X", a == b, Box::new(|| paint::copy(true)))}
            {item("Copy", "Ctrl C", a == b, Box::new(|| paint::copy(false)))}
            {item("Paste", "Ctrl V", false, Box::new(paste))}
            <hr />
            {item(
                "Insert image from this computer…",
                "",
                !google,
                Box::new(move || images::pick(move |files| editor.add_images(files, line))),
            )}
            {m.image
                .map(|key| item("Delete image", "Del", false, Box::new(move || editor.remove_image(&key))))}
            <hr />
            {item("Link", "Ctrl K", false, Box::new(move || editor.ask_link()))}
            {item("Comment", "Ctrl Alt M", !google, Box::new(move || editor.note()))}
            <p>"Shift + right-click for spelling"</p>
        </MenuBox>
    }
}

pub fn path(app: App, id: &str) -> String {
    app.tree.with(|t| {
        let names: Vec<_> =
            t.ancestors(id).iter().filter_map(|a| t.get(a)).map(|p| p.title.clone()).collect();
        names.join(" / ")
    })
}

#[component]
pub fn Toolbar(editor: Editor) -> impl IntoView {
    let act = editor.active;
    let button = move |label: &'static str, face: AnyView, on: Signal<bool>, run: Box<dyn Fn()>| {
        view! {
            <button
                class="tool"
                title=label
                aria-label=label
                aria-pressed=move || on.get().to_string()
                on:mousedown=|ev| ev.prevent_default()
                on:click=move |_| run()
            >
                {face}
            </button>
        }
    };
    let lit = move |f: fn(&Active) -> bool| Signal::derive(move || act.with(f));
    let icon = |d: &'static str| view! { <svg viewBox="0 0 20 20" aria-hidden="true"><path d=d /></svg> }.into_any();
    view! {
        <div class="toolbar" role="toolbar" aria-label="Formatting">
            <select
                aria-label="Paragraph style"
                prop:value=move || act.with(|a| if a.kind.is_empty() { "normal".into() } else { a.kind.clone() })
                on:change=move |ev| {
                    let kind = dom::kind_from(&event_target_value(&ev));
                    editor.paragraphs(|s| s.kind = kind);
                }
            >
                <option value="normal">"Normal text"</option>
                <option value="title">"Title"</option>
                <option value="subtitle">"Subtitle"</option>
                <option value="h1">"Heading 1"</option>
                <option value="h2">"Heading 2"</option>
                <option value="h3">"Heading 3"</option>
                <option value="h4">"Heading 4"</option>
                <option value="h5">"Heading 5"</option>
                <option value="h6">"Heading 6"</option>
            </select>
            {button("Bold (Ctrl+B)", view! { <b>"B"</b> }.into_any(), lit(|a| a.bold), Box::new(move || editor.bold()))}
            {button("Italic (Ctrl+I)", view! { <i>"I"</i> }.into_any(), lit(|a| a.italic), Box::new(move || editor.italic()))}
            {button("Underline (Ctrl+U)", view! { <u>"U"</u> }.into_any(), lit(|a| a.underline), Box::new(move || editor.underline()))}
            {button("Strikethrough (Alt+Shift+5)", view! { <s>"S"</s> }.into_any(), lit(|a| a.strike), Box::new(move || editor.strike()))}
            {button("Code (Ctrl+E)", icon("M7 5 2.5 10 7 15M13 5l4.5 5-4.5 5"), lit(|a| a.code), Box::new(move || editor.code()))}
            <span class="gap"></span>
            {button("Bulleted list (Ctrl+Shift+8)", icon("M8 5h9M8 10h9M8 15h9M3.5 5h.01M3.5 10h.01M3.5 15h.01"), lit(|a| a.list == "bullet"), Box::new(move || editor.set_list(ListKind::Bullet)))}
            {button("Numbered list (Ctrl+Shift+7)", icon("M9 5h8M9 10h8M9 15h8M3 3.5l1.2-.5v4M2.7 12.6c.3-1 2.3-1 2.2.2 0 .8-1.6 1.4-2.2 2.7H5"), lit(|a| a.list == "number"), Box::new(move || editor.set_list(ListKind::Number)))}
            {button("Checklist (Ctrl+Shift+9)", icon("M3 4h5v5H3zM11 6.5h6M3 12h5v5H3zM11 14.5h6"), lit(|a| a.list == "check"), Box::new(move || editor.set_list(ListKind::Check)))}
            <span class="gap"></span>
            {button("Align left (Ctrl+Shift+L)", icon("M3 5h14M3 10h8M3 15h11"), lit(|a| a.align == "start"), Box::new(move || editor.paragraphs(|s| s.align = Align::Start)))}
            {button("Align center (Ctrl+Shift+E)", icon("M3 5h14M6 10h8M4.5 15h11"), lit(|a| a.align == "center"), Box::new(move || editor.paragraphs(|s| s.align = Align::Center)))}
            {button("Align right (Ctrl+Shift+R)", icon("M3 5h14M9 10h8M6 15h11"), lit(|a| a.align == "end"), Box::new(move || editor.paragraphs(|s| s.align = Align::End)))}
            <span class="gap"></span>
            {button("Link (Ctrl+K)", icon("M8.5 11.5a3 3 0 0 0 4.3 0l2.9-2.9a3 3 0 0 0-4.3-4.3l-1 1M11.5 8.5a3 3 0 0 0-4.3 0l-2.9 2.9a3 3 0 0 0 4.3 4.3l1-1"), Signal::derive(|| false), Box::new(move || editor.ask_link()))}
            {button("Reference a page (@)", icon("M10 13a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM13 7v4.2c0 2.3 4 2.3 4-1.2a7 7 0 1 0-2.8 5.6"), Signal::derive(|| false), Box::new(move || {
                editor.change(|cells, (a, _)| {
                    let tight = a > 0 && matches!(cells[a - 1], Cell::Ch(c, _) if !c.is_whitespace());
                    let text = if tight { " @" } else { "@" };
                    cells.splice(a..a, text.chars().map(|c| Cell::Ch(c, Style::default())));
                    (a + text.len(), a + text.len())
                });
                editor.watch_mention();
            }))}
            {button("Comment (Ctrl+Alt+M)", icon("M3.5 4h13v9.5h-7L6 17v-3.5H3.5zM10 6.3v4.9M7.55 8.75h4.9"), Signal::derive(|| false), Box::new(move || editor.note()))}
        </div>
    }
}
