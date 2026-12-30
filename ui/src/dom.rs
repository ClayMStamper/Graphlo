//! Between a `Doc` and the editable HTML that shows it.
//!
//! Every block is one flat `<div class="b">` with its style in data attributes,
//! list items included, because that is how Google Docs sees a document. The
//! caret is given as an index into the document's cells.

use crate::images;
use graphlo_core::doc::*;
use graphlo_core::tree::Tree;
use std::fmt::Write;
use wasm_bindgen::JsCast;
use web_sys::{Element, Node, Range};

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn kind_name(k: ParaKind) -> String {
    match k {
        ParaKind::Normal => "normal".into(),
        ParaKind::Title => "title".into(),
        ParaKind::Subtitle => "subtitle".into(),
        ParaKind::Heading(n) => format!("h{n}"),
    }
}
pub fn kind_from(name: &str) -> ParaKind {
    match name {
        "title" => ParaKind::Title,
        "subtitle" => ParaKind::Subtitle,
        _ => match name.strip_prefix('h').and_then(|n| n.parse().ok()) {
            Some(n @ 1..=6) => ParaKind::Heading(n),
            _ => ParaKind::Normal,
        },
    }
}
fn list_from(name: &str) -> Option<ListKind> {
    Some(match name {
        "bullet" => ListKind::Bullet,
        "number" => ListKind::Number,
        "check" => ListKind::Check,
        _ => return None,
    })
}

/// `book` is the doc that the pages in `tree` are tabs of.
pub fn render(doc: &Doc, tree: &Tree, book: &str) -> String {
    let mut h = String::new();
    for b in &doc.blocks {
        match b {
            Block::Opaque(o) => {
                let data = escape(&serde_json::to_string(o).unwrap_or_default());
                let _ = write!(h, r#"<div class="opaque" contenteditable="false" data-opaque="{data}">"#);
                o.images.iter().filter(|p| p.cell.is_none()).for_each(|p| image(&mut h, &p.id, &p.src, "Image", p.width));
                if o.rows.is_empty() {
                    let _ = write!(h, "<div>{}</div>", escape(&o.label));
                } else {
                    h.push_str("<table>");
                    for (y, r) in o.rows.iter().enumerate() {
                        h.push_str("<tr>");
                        for (x, c) in r.iter().enumerate() {
                            let _ = write!(h, "<td>{}", escape(c));
                            let here = o.images.iter().filter(|p| p.cell == Some((y, x)));
                            here.for_each(|p| image(&mut h, &p.id, &p.src, "Image", p.width));
                            h.push_str("</td>");
                        }
                        h.push_str("</tr>");
                    }
                    h.push_str("</table>");
                }
                h.push_str("<small>Edit this in Google Docs</small></div>");
            }
            Block::Para(p) => {
                let _ = write!(h, r#"<div class="b" data-kind="{}""#, kind_name(p.style.kind));
                if let ParaKind::Heading(n) = p.style.kind {
                    let _ = write!(h, r#" role="heading" aria-level="{}""#, n + 1);
                }
                if p.style.align != Align::Start {
                    let _ = write!(h, r#" data-align="{}""#, align_name(p.style.align));
                }
                if let Some((k, level)) = p.style.list {
                    let k = match k {
                        ListKind::Bullet => "bullet",
                        ListKind::Number => "number",
                        ListKind::Check => "check",
                    };
                    let _ = write!(h, r#" data-list="{k}" data-level="{level}""#);
                }
                h.push('>');
                let mut filler = true;
                for i in &p.inlines {
                    match i {
                        Inline::Text { text, style } => {
                            run(&mut h, text, style, tree, book);
                            filler = text.ends_with('\u{b}');
                        }
                        Inline::Atom(a) => {
                            atom(&mut h, a);
                            filler = false;
                        }
                    }
                }
                h.push_str(if filler { "<br></div>" } else { "</div>" });
            }
        }
    }
    h
}

fn link_attrs(url: &str, shown: &str, tree: &Tree, book: &str) -> String {
    let page = tab_id(url, book).and_then(|id| tree.get(id));
    let class = if page.is_some() { "ref" } else { "ext" };
    // The link's words belong to the doc; say so when the page was renamed.
    let title = match page {
        Some(p) if p.title != shown => p.title.as_str(),
        Some(_) => "",
        None => url,
    };
    format!(r#"class="{class}" href="{}" title="{}""#, escape(url), escape(title))
}

fn run(h: &mut String, text: &str, s: &Style, tree: &Tree, book: &str) {
    let mut close = vec![];
    if let Some(url) = &s.link {
        let _ = write!(h, "<a {}>", link_attrs(url, text, tree, book));
        close.push("</a>");
    }
    for (on, open, end) in [
        (s.code, "<code>", "</code>"),
        (s.bold, "<b>", "</b>"),
        (s.italic, "<i>", "</i>"),
        (s.underline, "<u>", "</u>"),
        (s.strike, "<s>", "</s>"),
        (s.script == Script::Super, "<sup>", "</sup>"),
        (s.script == Script::Sub, "<sub>", "</sub>"),
        (s.caps, r#"<span class="caps">"#, "</span>"),
    ] {
        if on {
            h.push_str(open);
            close.push(end);
        }
    }
    let plain = |s: &str| escape(s).replace('\u{b}', "<br>");
    let mut at = 0;
    if s.link.is_none() {
        for r in bare_urls(text).filter(|r| doc_id(&text[r.clone()]).is_some()) {
            h.push_str(&plain(&text[at..r.start]));
            let url = escape(&text[r.clone()]);
            let _ = write!(h, r#"<span class="bare" data-url="{url}">{url}</span>"#);
            at = r.end;
        }
    }
    h.push_str(&plain(&text[at..]));
    close.iter().rev().for_each(|c| h.push_str(c));
}

/// `images::load` fills in those that are not known yet.
fn image(h: &mut String, key: &str, src: &str, label: &str, width: Option<u32>) {
    let (key, uri) = (escape(key), escape(src));
    let _ = write!(h, r#"<img alt="{label}" draggable="false" data-image="{key}" data-src="{uri}""#);
    if let Some(url) = images::known(&key) {
        let _ = write!(h, r#" src="{url}""#);
    }
    if let Some(w) = width {
        let _ = write!(h, r#" width="{w}""#);
    }
    h.push('>');
}

pub fn align_name(a: Align) -> &'static str {
    match a {
        Align::Start => "start",
        Align::Center => "center",
        Align::End => "end",
        Align::Justify => "justify",
    }
}

fn atom(h: &mut String, a: &Atom) {
    let data = escape(&serde_json::to_string(a).unwrap_or_default());
    let label = escape(&a.label);
    let class = if a.can_move() { "atom movable" } else { "atom" };
    let _ = write!(h, r#"<span class="{class}" contenteditable="false" data-atom="{data}""#);
    if let Some(l) = &a.link {
        let _ = write!(h, r#" data-url="{}""#, escape(l));
    }
    if let Some(why) = a.fixed.as_ref().filter(|_| a.image.is_some()) {
        let _ = write!(h, r#" title="This image {}, so it can only be moved in Google Docs""#, escape(why));
    }
    h.push('>');
    match &a.image {
        Some(src) => image(h, &a.key, src, &label, a.width),
        _ => h.push_str(&label),
    }
    h.push_str("</span>");
}

/// Changes what the page on screen says of an atom, without drawing it again.
pub fn touch(root: &Element, key: &str, change: &dyn Fn(&mut Atom)) {
    let Ok(all) = root.query_selector_all("[data-atom]") else { return };
    for e in (0..all.length()).filter_map(|i| all.item(i)?.dyn_into::<Element>().ok()) {
        let Some(mut a) = e.get_attribute("data-atom").and_then(|a| serde_json::from_str::<Atom>(&a).ok()) else { continue };
        if a.key != key {
            continue;
        }
        change(&mut a);
        let _ = e.set_attribute("data-atom", &serde_json::to_string(&a).unwrap_or_default());
        if let Ok(Some(img)) = e.query_selector("img") {
            let _ = img.set_attribute("data-image", &a.key);
            let _ = img.set_attribute("data-src", a.image.as_deref().unwrap_or_default());
        }
    }
}

/// A place in the page: a node and an offset in it.
pub type Point = (Node, u32);

struct Reader<'a> {
    cells: Vec<Cell>,
    probes: &'a [Point],
    found: Vec<Option<usize>>,
}

/// Reads the document back, and says at which cell each of `probes` is.
pub fn read(root: &Node, probes: &[Point]) -> (Doc, Vec<Option<usize>>) {
    let mut r = Reader { cells: vec![], probes, found: vec![None; probes.len()] };
    let kids = root.child_nodes();
    let mut loose = false;
    for i in 0..kids.length() {
        r.probe(root, i, 0);
        let Some(n) = kids.item(i) else { continue };
        let el = n.dyn_ref::<Element>();
        if let Some(o) = el.and_then(|e| e.get_attribute("data-opaque")) {
            r.end_loose(&mut loose);
            if let Ok(o) = serde_json::from_str(&o) {
                r.cells.push(Cell::Opaque(o));
            }
        } else if let Some(e) = el.filter(|e| matches!(e.tag_name().as_str(), "DIV" | "P")) {
            r.end_loose(&mut loose);
            let start = r.cells.len();
            r.children(e, &Style::default());
            r.end_block(start, block_style(e));
        } else {
            r.node(&n, &Style::default());
            loose = true;
        }
    }
    r.end_loose(&mut loose);
    r.probe(root, kids.length(), 0);
    if !r.cells.last().is_some_and(Cell::is_nl) {
        r.cells.push(Cell::Nl(ParaStyle::default()));
    }
    let last = r.cells.len() - 1;
    let found = r.found.into_iter().map(|f| f.map(|i| i.min(last))).collect();
    (Doc::from_cells(r.cells), found)
}

pub fn block_style(e: &Element) -> ParaStyle {
    let attr = |k: &str| e.get_attribute(k).unwrap_or_default();
    ParaStyle {
        kind: kind_from(&attr("data-kind")),
        list: list_from(&attr("data-list")).map(|k| (k, attr("data-level").parse().unwrap_or(0))),
        align: match attr("data-align").as_str() {
            "center" => Align::Center,
            "end" => Align::End,
            "justify" => Align::Justify,
            _ => Align::Start,
        },
    }
}

impl Reader<'_> {
    fn probe(&mut self, n: &Node, offset: u32, extra: usize) {
        for (p, f) in self.probes.iter().zip(&mut self.found) {
            if f.is_none() && p.1 == offset && p.0.is_same_node(Some(n)) {
                *f = Some(self.cells.len() + extra);
            }
        }
    }
    fn end_loose(&mut self, loose: &mut bool) {
        if std::mem::take(loose) {
            self.cells.push(Cell::Nl(ParaStyle::default()));
        }
    }
    fn end_block(&mut self, start: usize, style: ParaStyle) {
        // The last <br> only holds the line open.
        if self.cells.len() > start && matches!(self.cells.last(), Some(Cell::Ch('\u{b}', _))) {
            self.cells.pop();
            let end = self.cells.len();
            for f in self.found.iter_mut().flatten() {
                *f = (*f).min(end);
            }
        }
        self.cells.push(Cell::Nl(style));
    }
    fn children(&mut self, n: &Node, style: &Style) {
        let kids = n.child_nodes();
        for i in 0..kids.length() {
            self.probe(n, i, 0);
            if let Some(k) = kids.item(i) {
                self.node(&k, style);
            }
        }
        self.probe(n, kids.length(), 0);
    }
    fn node(&mut self, n: &Node, style: &Style) {
        if n.node_type() == Node::TEXT_NODE {
            let text = n.node_value().unwrap_or_default();
            let mut units = 0;
            for (i, c) in text.chars().enumerate() {
                self.probe(n, units, i);
                units += c.len_utf16() as u32;
            }
            self.probe(n, units, text.chars().count());
            let c = text.chars().map(|c| if c == '\n' { '\u{b}' } else { c });
            self.cells.extend(c.map(|c| Cell::Ch(c, style.clone())));
            return;
        }
        let Some(e) = n.dyn_ref::<Element>() else { return };
        if let Some(a) = e.get_attribute("data-atom") {
            if let Ok(a) = serde_json::from_str(&a) {
                self.cells.push(Cell::Atom(a));
            }
            return;
        }
        let mut s = style.clone();
        match e.tag_name().as_str() {
            "BR" => return self.cells.push(Cell::Ch('\u{b}', s)),
            "B" | "STRONG" => s.bold = true,
            "I" | "EM" => s.italic = true,
            "U" => s.underline = true,
            "S" | "STRIKE" | "DEL" => s.strike = true,
            "CODE" => s.code = true,
            "SUP" => s.script = Script::Super,
            "SUB" => s.script = Script::Sub,
            "SPAN" if e.class_name() == "caps" => s.caps = true,
            "A" => s.link = e.get_attribute("href").or(s.link),
            _ => {}
        }
        self.children(n, &s.normalized());
    }
}

/// The place in the page of cell number `index`.
pub fn locate(root: &Node, mut index: usize) -> Option<Point> {
    let kids = root.child_nodes();
    for i in 0..kids.length() {
        let b = kids.item(i)?;
        if b.dyn_ref::<Element>().is_some_and(|e| e.has_attribute("data-opaque")) {
            if index == 0 {
                return Some((root.clone(), i));
            }
            index -= 1;
            continue;
        }
        let mut leaves = vec![];
        gather(&b, false, &mut leaves);
        for (n, (leaf, in_link)) in leaves.iter().enumerate() {
            let last = n + 1 == leaves.len();
            if leaf.node_type() == Node::TEXT_NODE {
                let text = leaf.node_value().unwrap_or_default();
                let len = text.chars().count();
                // At the end of a link, prefer to be just outside of it.
                if index < len || (index == len && (last || !in_link)) {
                    let units: usize = text.chars().take(index).map(char::len_utf16).sum();
                    return Some((leaf.clone(), units as u32));
                }
                index -= len;
            } else {
                if index == 0 {
                    return before(leaf);
                }
                // The closing <br> is not a cell.
                if !(last && leaf.node_name() == "BR") {
                    index -= 1;
                }
            }
        }
        if index == 0 {
            return Some((b.clone(), b.child_nodes().length()));
        }
        index -= 1;
    }
    None
}

fn before(n: &Node) -> Option<Point> {
    let parent = n.parent_node()?;
    let kids = parent.child_nodes();
    let i = (0..kids.length()).find(|&i| kids.item(i).is_some_and(|k| k.is_same_node(Some(n))))?;
    Some((parent, i))
}

fn gather(n: &Node, in_link: bool, out: &mut Vec<(Node, bool)>) {
    let atom = n.dyn_ref::<Element>().is_some_and(|e| e.has_attribute("data-atom"));
    if n.node_type() == Node::TEXT_NODE || n.node_name() == "BR" || atom {
        return out.push((n.clone(), in_link));
    }
    let in_link = in_link || n.node_name() == "A";
    let kids = n.child_nodes();
    (0..kids.length()).filter_map(|i| kids.item(i)).for_each(|k| gather(&k, in_link, out));
}

/// The selection as (where it began, where the caret is), if inside `root`.
pub fn selection(root: &Node) -> Option<[Point; 2]> {
    let s = leptos::prelude::window().get_selection().ok()??;
    let (a, f) = (s.anchor_node()?, s.focus_node()?);
    (root.contains(Some(&a)) && root.contains(Some(&f)))
        .then(|| [(a, s.anchor_offset()), (f, s.focus_offset())])
}

pub fn select(root: &Node, from: usize, to: usize) {
    let (Some(a), Some(b)) = (locate(root, from), locate(root, to)) else { return };
    if let Ok(Some(s)) = leptos::prelude::window().get_selection() {
        let _ = s.set_base_and_extent(&a.0, a.1, &b.0, b.1);
    }
}

pub fn caret_range(root: &Node, at: usize) -> Option<Range> {
    let p = locate(root, at)?;
    let r = leptos::prelude::document().create_range().ok()?;
    r.set_start(&p.0, p.1).ok()?;
    r.collapse_with_to_start(true);
    Some(r)
}

/// The part of the page that shows these cells.
pub fn range(root: &Node, from: usize, to: usize) -> Option<Range> {
    let r = caret_range(root, from)?;
    let end = locate(root, to)?;
    r.set_end(&end.0, end.1).ok()?;
    Some(r)
}

/// Turns pasted HTML, from Google Docs or anywhere else, into blocks.
/// `keep` says which links inside a doc still lead somewhere here.
pub fn from_html(html: &str, keep: impl Fn(&str) -> bool + 'static) -> Option<Doc> {
    let parsed = web_sys::DomParser::new().ok()?.parse_from_string(html, web_sys::SupportedType::TextHtml).ok()?;
    let mut p = Paste { cells: vec![], open: false, depth: 0, keep: Box::new(keep) };
    p.walk(&parsed.body()?.into(), &Style::default(), ParaStyle::default());
    p.flush(ParaStyle::default());
    let doc = Doc::from_cells(p.cells);
    (!doc.blocks.is_empty()).then_some(doc)
}

struct Paste {
    cells: Vec<Cell>,
    open: bool,
    depth: u8,
    keep: Box<dyn Fn(&str) -> bool>,
}

impl Paste {
    fn flush(&mut self, style: ParaStyle) {
        if std::mem::take(&mut self.open) {
            while matches!(self.cells.last(), Some(Cell::Ch(' ' | '\u{b}', _))) {
                self.cells.pop();
            }
            self.cells.push(Cell::Nl(style));
        }
    }
    fn walk(&mut self, n: &Node, style: &Style, para: ParaStyle) {
        if n.node_type() == Node::TEXT_NODE {
            for c in n.node_value().unwrap_or_default().chars() {
                let c = if c == '\n' || c == '\t' { ' ' } else { c };
                let after_space = !self.open || matches!(self.cells.last(), Some(Cell::Ch(' ' | '\u{b}', _)));
                if c == ' ' && after_space {
                    continue;
                }
                self.cells.push(Cell::Ch(c, style.clone().normalized()));
                self.open = true;
            }
            return;
        }
        let Some(e) = n.dyn_ref::<Element>() else { return };
        let tag = e.tag_name();
        let mut s = style.clone();
        match tag.as_str() {
            "SCRIPT" | "STYLE" | "TITLE" | "META" | "SMALL" => return,
            "BR" => {
                if self.open {
                    self.cells.push(Cell::Ch('\u{b}', s));
                }
                return;
            }
            "B" | "STRONG" => s.bold = true,
            "I" | "EM" => s.italic = true,
            "U" => s.underline = true,
            "S" | "STRIKE" | "DEL" => s.strike = true,
            "CODE" | "PRE" => s.code = true,
            "SUP" => s.script = Script::Super,
            "SUB" => s.script = Script::Sub,
            "SPAN" if e.class_name() == "caps" => s.caps = true,
            "A" => s.link = e.get_attribute("href").filter(|h| h.starts_with("http") || (self.keep)(h)),
            _ => {}
        }
        // Google Docs puts its formatting in inline styles, "bold: no" included.
        let css = e.get_attribute("style").unwrap_or_default();
        for rule in css.split(';') {
            let Some((k, v)) = rule.split_once(':') else { continue };
            match (k.trim(), v.trim()) {
                ("font-weight", v) => s.bold = v == "bold" || v.parse::<u32>().is_ok_and(|w| w >= 600),
                ("font-style", v) => s.italic = v == "italic",
                ("text-decoration" | "text-decoration-line", v) => {
                    s.underline = v.contains("underline");
                    s.strike = v.contains("line-through");
                }
                _ => {}
            }
        }
        let own = e.has_attribute("data-kind").then(|| block_style(e));
        let block = match tag.as_str() {
            _ if own.is_some() => own,
            "H1" | "H2" | "H3" | "H4" | "H5" | "H6" => {
                s.bold = false;
                Some(ParaStyle { kind: kind_from(&tag.to_lowercase()), ..Default::default() })
            }
            "LI" => {
                let ordered = e.parent_element().is_some_and(|p| p.tag_name() == "OL");
                let k = if ordered { ListKind::Number } else { ListKind::Bullet };
                Some(ParaStyle { list: Some((k, self.depth.saturating_sub(1).min(8))), ..Default::default() })
            }
            "P" | "DIV" | "PRE" | "TR" | "BLOCKQUOTE" | "SECTION" | "ARTICLE" | "UL" | "OL" | "TABLE" => Some(para),
            _ => None,
        };
        let nested = matches!(tag.as_str(), "UL" | "OL");
        self.depth += nested as u8;
        if block.is_some() {
            self.flush(para);
        }
        let inner = block.unwrap_or(para);
        let kids = n.child_nodes();
        (0..kids.length()).filter_map(|i| kids.item(i)).for_each(|k| self.walk(&k, &s, inner));
        if block.is_some() {
            self.flush(inner);
        } else if matches!(tag.as_str(), "TD" | "TH") && self.open {
            self.cells.push(Cell::Ch(' ', Style::default()));
        }
        self.depth -= nested as u8;
    }
}
