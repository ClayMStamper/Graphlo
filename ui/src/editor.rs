//! The page editor. Typing is left to the browser; everything else (formatting,
//! lists, references, pasting, undo) is done on the document model and drawn
//! again, so what is on screen is always something Google Docs can hold.

use crate::app::{App, Dialog};
use crate::{dom, shell};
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
            self.draw(&doc, Some(sel));
            self.mention.set(None);
            self.app.edited(doc);
        }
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

    fn toggle(self, set: fn(&mut Style) -> &mut bool, command: &str) {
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
            let all = cells[a..b].iter().all(|c| match c {
                Cell::Ch(_, s) => *set(&mut s.clone()),
                _ => true,
            });
            for c in &mut cells[a..b] {
                if let Cell::Ch(_, s) = c {
                    *set(s) = !all;
                }
            }
            (a, b)
        });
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
        let heading = |n| ParaStyle { kind: ParaKind::Heading(n), list: None };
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
        let ctrl = ev.ctrl_key() || ev.meta_key();
        if ctrl && !ev.alt_key() {
            match key.to_lowercase().as_str() {
                "b" => self.toggle(|s| &mut s.bold, "bold"),
                "i" => self.toggle(|s| &mut s.italic, "italic"),
                "u" => self.toggle(|s| &mut s.underline, "underline"),
                "e" => self.toggle(|s| &mut s.code, ""),
                "z" => self.travel(!ev.shift_key()),
                "y" => self.travel(false),
                _ => return,
            }
            return ev.prevent_default();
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
                    if s.list.take().is_none() {
                        s.kind = ParaKind::Normal;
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
        let url = text.trim();
        if !url.contains(char::is_whitespace) && url.starts_with("http") {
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
        let html = data.get_data("text/html").unwrap_or_default();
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
            on:drop=move |ev| ev.prevent_default()
            on:click=move |ev| editor.on_click(ev)
            on:blur=move |_| editor.mention.set(None)
        ></div>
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
            {button("Bold (Ctrl+B)", view! { <b>"B"</b> }.into_any(), lit(|a| a.bold), Box::new(move || editor.toggle(|s| &mut s.bold, "bold")))}
            {button("Italic (Ctrl+I)", view! { <i>"I"</i> }.into_any(), lit(|a| a.italic), Box::new(move || editor.toggle(|s| &mut s.italic, "italic")))}
            {button("Underline (Ctrl+U)", view! { <u>"U"</u> }.into_any(), lit(|a| a.underline), Box::new(move || editor.toggle(|s| &mut s.underline, "underline")))}
            {button("Strikethrough", view! { <s>"S"</s> }.into_any(), lit(|a| a.strike), Box::new(move || editor.toggle(|s| &mut s.strike, "strikeThrough")))}
            {button("Code (Ctrl+E)", icon("M7 5 2.5 10 7 15M13 5l4.5 5-4.5 5"), lit(|a| a.code), Box::new(move || editor.toggle(|s| &mut s.code, "")))}
            <span class="gap"></span>
            {button("Bulleted list", icon("M8 5h9M8 10h9M8 15h9M3.5 5h.01M3.5 10h.01M3.5 15h.01"), lit(|a| a.list == "bullet"), Box::new(move || editor.set_list(ListKind::Bullet)))}
            {button("Numbered list", icon("M9 5h8M9 10h8M9 15h8M3 3.5l1.2-.5v4M2.7 12.6c.3-1 2.3-1 2.2.2 0 .8-1.6 1.4-2.2 2.7H5"), lit(|a| a.list == "number"), Box::new(move || editor.set_list(ListKind::Number)))}
            {button("Checklist", icon("M3 4h5v5H3zM11 6.5h6M3 12h5v5H3zM11 14.5h6"), lit(|a| a.list == "check"), Box::new(move || editor.set_list(ListKind::Check)))}
            <span class="gap"></span>
            {button("Link", icon("M8.5 11.5a3 3 0 0 0 4.3 0l2.9-2.9a3 3 0 0 0-4.3-4.3l-1 1M11.5 8.5a3 3 0 0 0-4.3 0l-2.9 2.9a3 3 0 0 0 4.3 4.3l1-1"), Signal::derive(|| false), Box::new(move || {
                // The dialog takes the focus, so note the selection first.
                if let Some((doc, sel)) = editor.read() {
                    editor.commit(doc, sel, false);
                }
                editor.app.dialog.set(Dialog::Link);
            }))}
            {button("Reference a page (@)", icon("M10 13a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM13 7v4.2c0 2.3 4 2.3 4-1.2a7 7 0 1 0-2.8 5.6"), Signal::derive(|| false), Box::new(move || {
                editor.change(|cells, (a, _)| {
                    let tight = a > 0 && matches!(cells[a - 1], Cell::Ch(c, _) if !c.is_whitespace());
                    let text = if tight { " @" } else { "@" };
                    cells.splice(a..a, text.chars().map(|c| Cell::Ch(c, Style::default())));
                    (a + text.len(), a + text.len())
                });
                editor.watch_mention();
            }))}
        </div>
    }
}
