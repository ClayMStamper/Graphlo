//! The editable view of a Google Doc.
//!
//! A document is a list of blocks. Paragraphs are fully editable. Anything the
//! editor cannot rebuild (tables, images, people chips...) is carried along as
//! an opaque block or atom that knows only its identity and its length.

use serde::{Deserialize, Serialize};
use std::hash::{Hash, Hasher};

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub script: Script,
    pub caps: bool,
    pub link: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Script {
    #[default]
    None,
    Super,
    Sub,
}

impl Style {
    /// Docs underlines links by itself, so an underline on a link says nothing.
    pub fn normalized(mut self) -> Self {
        if self.link.is_some() {
            self.underline = false;
        }
        self
    }
}

/// A non-text element inside a paragraph. Two atoms are the same if their keys
/// are; the rest is presentation (image addresses, for one, expire).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Atom {
    pub key: String,
    pub label: String,
    pub len: u32,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub image: Option<String>,
    /// How wide the image is in the doc, in CSS pixels.
    #[serde(default)]
    pub width: Option<u32>,
    /// The width and height of an image in points, as Google has them.
    #[serde(default)]
    pub size: Option<(f64, f64)>,
    /// Why Graphlo cannot move this image without spoiling it.
    #[serde(default)]
    pub fixed: Option<String>,
}

impl Atom {
    /// An image that can be put back elsewhere just as it is.
    pub fn can_move(&self) -> bool {
        self.image.is_some() && self.size.is_some() && self.fixed.is_none()
    }
    /// A link chip can be recreated as a plain link, so it may be deleted.
    pub fn is_protected(&self) -> bool {
        self.link.is_none()
    }
}
impl PartialEq for Atom {
    fn eq(&self, o: &Self) -> bool {
        self.key == o.key
    }
}
impl Eq for Atom {}
impl Hash for Atom {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.key.hash(h)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Inline {
    Text { text: String, style: Style },
    Atom(Atom),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ParaKind {
    #[default]
    Normal,
    Title,
    Subtitle,
    Heading(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ListKind {
    Bullet,
    Number,
    Check,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ParaStyle {
    pub kind: ParaKind,
    pub list: Option<(ListKind, u8)>,
    #[serde(default)]
    pub align: Align,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    Justify,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Para {
    pub style: ParaStyle,
    pub inlines: Vec<Inline>,
}

/// A block shown read-only: a table, a table of contents, a section break.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Opaque {
    pub key: String,
    pub label: String,
    pub len: u32,
    #[serde(default)]
    pub rows: Vec<Vec<String>>,
    #[serde(default)]
    pub links: Vec<String>,
    #[serde(default)]
    pub images: Vec<Picture>,
}

/// An image in a read-only block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    #[serde(default)]
    pub id: String,
    pub src: String,
    pub width: Option<u32>,
    /// The row and column, when it is in a table.
    pub cell: Option<(usize, usize)>,
}
impl PartialEq for Opaque {
    fn eq(&self, o: &Self) -> bool {
        self.key == o.key
    }
}
impl Eq for Opaque {}
impl Hash for Opaque {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.key.hash(h)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Block {
    Para(Para),
    Opaque(Opaque),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Doc {
    pub blocks: Vec<Block>,
}

/// One position in the flat stream that Google Docs really edits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Cell {
    Ch(char, Style),
    Atom(Atom),
    /// The end of a paragraph, which is also where its style lives.
    Nl(ParaStyle),
    Opaque(Opaque),
}

impl Cell {
    /// Length in the UTF-16 units that Docs counts in.
    pub fn len16(&self) -> u32 {
        match self {
            Cell::Ch(c, _) => c.len_utf16() as u32,
            Cell::Atom(a) => a.len,
            Cell::Nl(_) => 1,
            Cell::Opaque(o) => o.len,
        }
    }
    pub fn is_nl(&self) -> bool {
        matches!(self, Cell::Nl(_))
    }
    pub fn is_opaque(&self) -> bool {
        matches!(self, Cell::Opaque(_))
    }
    /// Content that the editor could not put back once deleted.
    pub fn is_protected(&self) -> bool {
        match self {
            Cell::Opaque(_) => true,
            Cell::Atom(a) => a.is_protected(),
            _ => false,
        }
    }
    pub fn can_move(&self) -> bool {
        matches!(self, Cell::Atom(a) if a.can_move())
    }
    /// Identity ignoring formatting.
    pub fn content(&self) -> Content {
        match self {
            Cell::Ch(c, _) => Content::Ch(*c),
            Cell::Nl(_) => Content::Nl,
            Cell::Atom(a) => Content::Obj(a.key.clone()),
            Cell::Opaque(o) => Content::Obj(o.key.clone()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Content {
    Ch(char),
    Nl,
    Obj(String),
}

impl Para {
    pub fn text(style: ParaStyle, text: &str) -> Para {
        let mut p = Para { style, inlines: vec![] };
        p.push_text(text, Style::default());
        p
    }
    pub fn push_text(&mut self, text: &str, style: Style) {
        if text.is_empty() {
            return;
        }
        let style = style.normalized();
        if let Some(Inline::Text { text: t, style: s }) = self.inlines.last_mut() {
            if *s == style {
                t.push_str(text);
                return;
            }
        }
        self.inlines.push(Inline::Text { text: text.into(), style });
    }
    pub fn plain(&self) -> String {
        self.inlines
            .iter()
            .map(|i| match i {
                Inline::Text { text, .. } => text.as_str(),
                Inline::Atom(a) => a.label.as_str(),
            })
            .collect()
    }
}

impl Block {
    pub fn cells(&self, out: &mut Vec<Cell>) {
        match self {
            Block::Opaque(o) => out.push(Cell::Opaque(o.clone())),
            Block::Para(p) => {
                for i in &p.inlines {
                    match i {
                        Inline::Text { text, style } => {
                            out.extend(text.chars().map(|c| Cell::Ch(c, style.clone())))
                        }
                        Inline::Atom(a) => out.push(Cell::Atom(a.clone())),
                    }
                }
                out.push(Cell::Nl(p.style));
            }
        }
    }
}

impl Doc {
    pub fn empty() -> Doc {
        Doc { blocks: vec![Block::Para(Para::default())] }
    }

    pub fn cells(&self) -> Vec<Cell> {
        let mut out = vec![];
        for b in &self.blocks {
            b.cells(&mut out);
        }
        out
    }

    pub fn from_cells(cells: impl IntoIterator<Item = Cell>) -> Doc {
        let mut blocks = vec![];
        let mut open: Option<Para> = None;
        for c in cells {
            match c {
                Cell::Ch(c, s) => {
                    open.get_or_insert_default().push_text(c.encode_utf8(&mut [0; 4]), s)
                }
                Cell::Atom(a) => open.get_or_insert_default().inlines.push(Inline::Atom(a)),
                Cell::Nl(style) => {
                    let mut p = open.take().unwrap_or_default();
                    p.style = style;
                    blocks.push(Block::Para(p));
                }
                Cell::Opaque(o) => {
                    blocks.extend(open.take().map(Block::Para));
                    blocks.push(Block::Opaque(o));
                }
            }
        }
        blocks.extend(open.map(Block::Para));
        Doc { blocks }
    }

    pub fn atoms(&self) -> impl Iterator<Item = &Atom> {
        let inlines = self.blocks.iter().flat_map(|b| if let Block::Para(p) = b { &p.inlines[..] } else { &[] });
        inlines.filter_map(|i| if let Inline::Atom(a) = i { Some(a) } else { None })
    }
    pub fn atoms_mut(&mut self) -> impl Iterator<Item = &mut Atom> {
        let inlines =
            self.blocks.iter_mut().flat_map(|b| if let Block::Para(p) = b { &mut p.inlines[..] } else { &mut [] });
        inlines.filter_map(|i| if let Inline::Atom(a) = i { Some(a) } else { None })
    }

    /// The tabs of the doc `home` that this one points at, in order, without
    /// repeats.
    pub fn references(&self, home: &str) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        let mut add = |url: &str| {
            if let Some(id) = tab_id(url, home) {
                if !out.iter().any(|x| x == id) {
                    out.push(id.to_string());
                }
            }
        };
        for b in &self.blocks {
            match b {
                Block::Opaque(o) => o.links.iter().for_each(|l| add(l)),
                Block::Para(p) => {
                    for i in &p.inlines {
                        match i {
                            Inline::Text { style, text } => match &style.link {
                                Some(l) => add(l),
                                None => bare_urls(text).for_each(|r| add(&text[r])),
                            },
                            Inline::Atom(a) => a.link.iter().for_each(|l| add(l)),
                        }
                    }
                }
            }
        }
        out
    }

    pub fn plain(&self) -> String {
        let mut s = String::new();
        for b in &self.blocks {
            if let Block::Para(p) = b {
                s.push_str(&p.plain());
                s.push('\n');
            }
        }
        s
    }
}

/// Where web addresses typed as plain text sit in `text`. People paste those
/// into Google Docs without turning them into links.
pub fn bare_urls(text: &str) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at + text[at..].find("http")?;
        let len = text[start..]
            .find(|c: char| c.is_whitespace() || "<>\"'()[]|".contains(c))
            .unwrap_or(text.len() - start);
        at = start + len;
        Some(start..at)
    })
}

pub fn doc_url(id: &str) -> String {
    format!("https://docs.google.com/document/d/{id}/edit")
}
pub fn tab_url(doc: &str, tab: &str) -> String {
    format!("{}?tab={tab}", doc_url(doc))
}
/// A link to a tab of the same doc, as Google Docs itself makes them. Links
/// inside a doc have no address, so they are written `#kind=id` here.
pub fn tab_link(tab: &str) -> String {
    format!("#tab={tab}")
}

/// The tab a link leads to, for any way of pointing at a tab of the doc `home`:
/// a link to the tab, to a heading or bookmark in it, or its web address.
pub fn tab_id<'a>(link: &'a str, home: &str) -> Option<&'a str> {
    let tail = match link.strip_prefix('#') {
        Some(t) => t,
        None if doc_id(link) == Some(home) => link.split_once('?')?.1,
        None => return None,
    };
    param(tail, "tab")
}
/// The `?tab=` in the web address of a doc.
pub fn web_tab(url: &str) -> Option<&str> {
    param(url.split_once('?')?.1, "tab")
}
fn param<'a>(tail: &'a str, name: &str) -> Option<&'a str> {
    tail.split(['&', '#'])
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.trim_end_matches([',', ';', ':', '!', '.']))
        .filter(|v| !v.is_empty())
}

/// The file id in a Google Docs or Drive link.
pub fn doc_id(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    let tail = match host {
        "docs.google.com" if path.starts_with("document/") => path.split_once("/d/")?.1,
        "drive.google.com" => match path.split_once("file/d/") {
            Some((_, t)) => t,
            None => path.split_once("id=")?.1,
        },
        _ => return None,
    };
    let end = tail
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(tail.len());
    // "/d/e/..." is a published copy, which has a different id.
    (end > 1).then(|| &tail[..end])
}
