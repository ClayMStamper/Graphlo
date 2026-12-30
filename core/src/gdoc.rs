//! Reads the JSON that `documents.get` returns when asked for every tab.

use crate::comments::{self, Comment};
use crate::doc::*;
use crate::tree::Page;
use serde_json::Value;

pub const CODE_FONT: &str = "Roboto Mono";
const CODE_FONTS: [&str; 7] = [
    CODE_FONT, "Courier New", "Consolas", "Source Code Pro", "Inconsolata", "Fira Code", "JetBrains Mono",
];

/// A Google Doc: the workspace. Its tabs are the pages.
#[derive(Clone, Debug, Default)]
pub struct Book {
    pub id: String,
    pub title: String,
    pub revision: Option<String>,
    pub tabs: Vec<(Page, Doc)>,
    pub comments: Vec<Comment>,
}

pub fn parse_book(json: &Value) -> Book {
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    let mut tabs = vec![];
    collect_tabs(&json["tabs"], None, &mut tabs);
    Book {
        id: text(&json["documentId"]),
        title: text(&json["title"]),
        revision: json["revisionId"].as_str().map(Into::into),
        comments: comments::parse(json, &tabs),
        tabs,
    }
}

fn collect_tabs(list: &Value, parent: Option<&str>, out: &mut Vec<(Page, Doc)>) {
    for (i, t) in items(list).iter().enumerate() {
        let p = &t["tabProperties"];
        let Some(id) = p["tabId"].as_str() else { continue };
        let page = Page {
            id: id.into(),
            title: p["title"].as_str().unwrap_or("").into(),
            parent: parent.map(Into::into),
            // The order they come in is the order they are shown in.
            order: i as f64,
            icon: p["iconEmoji"].as_str().filter(|e| !e.is_empty()).map(Into::into),
        };
        out.push((page, parse_tab(&t["documentTab"])));
        collect_tabs(&t["childTabs"], Some(id), out);
    }
}

/// The content of one tab.
pub fn parse_tab(json: &Value) -> Doc {
    let mut blocks = vec![];
    for el in items(&json["body"]["content"]) {
        let (start, end) = span(el);
        let len = end.saturating_sub(start);
        if el.get("sectionBreak").is_some() {
            // Every body opens with one, at index 0, outside the text.
            if start > 0 {
                blocks.push(opaque(el, "Section break", len, json));
            }
        } else if let Some(p) = el.get("paragraph") {
            if p.get("positionedObjectIds").is_some_and(|v| !items(v).is_empty()) {
                // Deleting this paragraph would take its floating image along.
                let mut b = opaque(el, &paragraph(p, json).plain(), len, json);
                if let Block::Opaque(o) = &mut b {
                    let floating = items(&p["positionedObjectIds"]).iter().filter_map(|id| {
                        let id = id.as_str()?;
                        let o = &json["positionedObjects"][id]["positionedObjectProperties"];
                        picture(id, &o["embeddedObject"], None)
                    });
                    let floating: Vec<Picture> = floating.collect();
                    o.images.splice(0..0, floating);
                    if o.images.is_empty() && o.label.is_empty() {
                        o.label = "Drawing".into();
                    }
                }
                blocks.push(b);
            } else {
                blocks.push(Block::Para(paragraph(p, json)));
            }
        } else if el.get("table").is_some() {
            blocks.push(opaque(el, "Table", len, json));
        } else if el.get("tableOfContents").is_some() {
            let mut b = opaque(el, "Table of contents", len, json);
            if let Block::Opaque(o) = &mut b {
                o.links.clear();
            }
            blocks.push(b);
        } else {
            blocks.push(opaque(el, "Unsupported content", len, json));
        }
    }
    if blocks.is_empty() {
        blocks = Doc::empty().blocks;
    }
    Doc { blocks }
}

fn items(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn span(el: &Value) -> (u32, u32) {
    let n = |k: &str| el[k].as_u64().unwrap_or(0) as u32;
    (n("startIndex"), n("endIndex"))
}

fn paragraph(p: &Value, json: &Value) -> Para {
    let ps = &p["paragraphStyle"];
    let named = ps["namedStyleType"].as_str().unwrap_or("");
    let kind = match named {
        "TITLE" => ParaKind::Title,
        "SUBTITLE" => ParaKind::Subtitle,
        _ => match named.strip_prefix("HEADING_").and_then(|n| n.parse().ok()) {
            Some(n) => ParaKind::Heading(n),
            None => ParaKind::Normal,
        },
    };
    let align = match ps["alignment"].as_str() {
        Some("CENTER") => Align::Center,
        Some("END") => Align::End,
        Some("JUSTIFIED") => Align::Justify,
        _ => Align::Start,
    };
    let list = p.get("bullet").map(|b| {
        let level = b["nestingLevel"].as_u64().unwrap_or(0);
        let l = &json["lists"][b["listId"].as_str().unwrap_or("")]["listProperties"]
            ["nestingLevels"][level as usize];
        let kind = if l.get("glyphSymbol").is_some() {
            ListKind::Bullet
        } else {
            match l["glyphType"].as_str() {
                // Docs reports a checklist as a level with neither glyph.
                None | Some("GLYPH_TYPE_UNSPECIFIED") => ListKind::Check,
                Some("NONE") => ListKind::Bullet,
                Some(_) => ListKind::Number,
            }
        };
        (kind, level.min(8) as u8)
    });
    let mut out = Para { style: ParaStyle { kind, list, align }, inlines: vec![] };
    let els = items(&p["elements"]);
    for (i, el) in els.iter().enumerate() {
        let (start, end) = span(el);
        let len = end.saturating_sub(start);
        let run = el.get("textRun");
        let content = run.and_then(|r| r["content"].as_str());
        match content {
            Some(c) if c.encode_utf16().count() as u32 == len => {
                let c = if i + 1 == els.len() { c.strip_suffix('\n').unwrap_or(c) } else { c };
                out.push_text(c, text_style(&run.unwrap()["textStyle"]));
            }
            _ => out.inlines.push(Inline::Atom(atom(el, len, json))),
        }
    }
    out
}

fn text_style(s: &Value) -> Style {
    let on = |k: &str| s[k].as_bool().unwrap_or(false);
    let font = s["weightedFontFamily"]["fontFamily"].as_str().unwrap_or("");
    Style {
        bold: on("bold"),
        italic: on("italic"),
        underline: on("underline"),
        strike: on("strikethrough"),
        code: CODE_FONTS.contains(&font),
        script: match s["baselineOffset"].as_str() {
            Some("SUPERSCRIPT") => Script::Super,
            Some("SUBSCRIPT") => Script::Sub,
            _ => Script::None,
        },
        caps: on("smallCaps"),
        link: link(&s["link"]),
    }
    .normalized()
}

/// Links inside the document are kept as `#...` so they round-trip as "some
/// link" and are never rewritten unless the text itself is retyped.
fn link(l: &Value) -> Option<String> {
    if let Some(u) = l["url"].as_str() {
        return Some(u.into());
    }
    for (new, old, pre) in [("heading", "headingId", "heading"), ("bookmark", "bookmarkId", "bookmark")] {
        if let Some(id) = l[new]["id"].as_str().or(l[old].as_str()) {
            let tab = l[new]["tabId"].as_str().map(|t| format!("&tab={t}")).unwrap_or_default();
            return Some(format!("#{pre}={id}{tab}"));
        }
    }
    l["tabId"].as_str().map(|t| format!("#tab={t}"))
}

fn atom(el: &Value, len: u32, json: &Value) -> Atom {
    let mut a = Atom { key: key(el), len, ..Default::default() };
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    if let Some(r) = el.get("richLink") {
        let p = &r["richLinkProperties"];
        a.label = text(&p["title"]);
        a.link = p["uri"].as_str().map(Into::into);
        if a.label.is_empty() {
            a.label = a.link.clone().unwrap_or("Link".into());
        }
    } else if let Some(p) = el.get("person") {
        let p = &p["personProperties"];
        a.label = text(&p["name"]);
        if a.label.is_empty() {
            a.label = text(&p["email"]);
        }
    } else if let Some(o) = el.get("inlineObjectElement") {
        let id = o["inlineObjectId"].as_str().unwrap_or("");
        let e = &json["inlineObjects"][id]["inlineObjectProperties"]["embeddedObject"];
        if !id.is_empty() {
            a.key = image_key(id);
        }
        if let Some(p) = picture(id, e, None) {
            (a.image, a.width) = (Some(p.src), p.width);
        }
        let points = |v: &Value| v["magnitude"].as_f64().filter(|m| *m > 0.0);
        a.size = points(&e["size"]["width"]).zip(points(&e["size"]["height"]));
        a.fixed = fixed(o, e);
        a.label = text(&e["title"]);
        if a.label.is_empty() {
            a.label = "Image".into();
        }
    } else if let Some(d) = el.get("dateElement") {
        a.label = text(&d["dateElementProperties"]["displayText"]);
        if a.label.is_empty() {
            a.label = "Date".into();
        }
    } else {
        let names = [
            ("horizontalRule", "Horizontal rule"),
            ("pageBreak", "Page break"),
            ("columnBreak", "Column break"),
            ("footnoteReference", "Footnote"),
            ("equation", "Equation"),
            ("dropdown", "Dropdown"),
            ("autoText", "Auto text"),
        ];
        a.label = names
            .iter()
            .find(|(k, _)| el.get(k).is_some())
            .map_or("Unsupported content", |(_, n)| n)
            .into();
    }
    a
}

/// The key of the image that Google calls `id`.
pub fn image_key(id: &str) -> String {
    format!("i{id}")
}

/// Moving an image means inserting it anew, and Google takes no more than its
/// address and size then. So say what would be lost.
fn fixed(element: &Value, embedded: &Value) -> Option<String> {
    let image = &embedded["imageProperties"];
    let set = |v: &Value| v.as_f64().is_some_and(|x| x != 0.0);
    let any = |v: &Value| v.as_object().is_some_and(|o| o.values().any(set));
    let says = |v: &Value| v.as_str().is_some_and(|s| !s.is_empty());
    let border = &embedded["embeddedObjectBorder"];
    let why = if any(&image["cropProperties"]) {
        "is cropped"
    } else if set(&image["angle"]) {
        "is rotated"
    } else if ["brightness", "contrast", "transparency"].iter().any(|k| set(&image[k])) {
        "has colour adjustments"
    } else if border["propertyState"] == "RENDERED" && set(&border["width"]["magnitude"]) {
        "has a border"
    } else if says(&embedded["title"]) || says(&embedded["description"]) {
        "has alt text"
    } else if embedded.get("linkedContentReference").is_some() {
        "is linked to a spreadsheet"
    } else if element["textStyle"].get("link").is_some() {
        "has a link"
    } else if ["suggestedInsertionIds", "suggestedDeletionIds"].iter().any(|k| element.get(k).is_some()) {
        "is part of a suggestion"
    } else {
        return None;
    };
    Some(why.into())
}

fn picture(id: &str, embedded: &Value, cell: Option<(usize, usize)>) -> Option<Picture> {
    let src = embedded["imageProperties"]["contentUri"].as_str()?.to_string();
    // Points, of which there are 72 in the 96 pixels of an inch.
    let width = embedded["size"]["width"]["magnitude"].as_f64().map(|w| (w * 96.0 / 72.0).round() as u32);
    Some(Picture { id: id.into(), src, width: width.filter(|w| *w > 0), cell })
}

/// The images that sit in the text somewhere inside `v`.
fn collect_images(v: &Value, json: &Value, cell: Option<(usize, usize)>, out: &mut Vec<Picture>) {
    match v {
        Value::Array(a) => a.iter().for_each(|x| collect_images(x, json, cell, out)),
        Value::Object(o) => {
            if let Some(id) = o.get("inlineObjectId").and_then(Value::as_str) {
                let e = &json["inlineObjects"][id]["inlineObjectProperties"]["embeddedObject"];
                out.extend(picture(id, e, cell));
            }
            o.values().for_each(|x| collect_images(x, json, cell, out));
        }
        _ => {}
    }
}

fn opaque(el: &Value, label: &str, len: u32, json: &Value) -> Block {
    let mut images = vec![];
    if let Some(p) = el.get("paragraph") {
        collect_images(p, json, None, &mut images);
    }
    for (r, row) in items(&el["table"]["tableRows"]).iter().enumerate() {
        for (c, x) in items(&row["tableCells"]).iter().enumerate() {
            collect_images(x, json, Some((r, c)), &mut images);
        }
    }
    let mut links = vec![];
    collect_links(el, &mut links);
    let rows = items(&el["table"]["tableRows"])
        .iter()
        .map(|r| {
            items(&r["tableCells"])
                .iter()
                .map(|c| {
                    let mut s = String::new();
                    collect_text(&c["content"], &mut s);
                    s.trim_end().to_string()
                })
                .collect()
        })
        .collect();
    Block::Opaque(Opaque { key: key(el), label: label.into(), len, rows, links, images })
}

fn collect_text(v: &Value, out: &mut String) {
    match v {
        Value::Array(a) => a.iter().for_each(|x| collect_text(x, out)),
        Value::Object(o) => {
            if let Some(c) = o.get("textRun").and_then(|t| t["content"].as_str()) {
                out.push_str(c);
            } else if let Some(t) = o.get("richLinkProperties").and_then(|t| t["title"].as_str()) {
                out.push_str(t);
            } else {
                o.values().for_each(|x| collect_text(x, out));
            }
        }
        _ => {}
    }
}

fn collect_links(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Array(a) => a.iter().for_each(|x| collect_links(x, out)),
        Value::Object(o) => {
            for (k, x) in o {
                match (k.as_str(), x) {
                    ("url" | "uri", Value::String(s)) => out.push(s.clone()),
                    ("link", x) if x.get("url").is_none() => out.extend(link(x)),
                    _ => collect_links(x, out),
                }
            }
        }
        _ => {}
    }
}

/// A content hash that ignores where in the document the element sits.
fn key(el: &Value) -> String {
    fn feed(v: &Value, h: &mut u64) {
        let mut eat = |s: &str| {
            for b in s.bytes().chain([0xff]) {
                *h = (*h ^ b as u64).wrapping_mul(0x100000001b3);
            }
        };
        match v {
            Value::Object(o) => {
                eat("{");
                for (k, x) in o {
                    if k != "startIndex" && k != "endIndex" {
                        for b in k.bytes() {
                            *h = (*h ^ b as u64).wrapping_mul(0x100000001b3);
                        }
                        feed(x, h);
                    }
                }
            }
            Value::Array(a) => {
                eat("[");
                a.iter().for_each(|x| feed(x, h));
            }
            other => eat(&other.to_string()),
        }
    }
    let mut h = 0xcbf29ce484222325;
    feed(el, &mut h);
    format!("k{h:016x}")
}
