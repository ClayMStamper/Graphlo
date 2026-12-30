//! Turns "the document was `base`, the user made it `target`" into the smallest
//! set of `documents.batchUpdate` requests.
//!
//! Only what changed is touched, so formatting Graphlo knows nothing about
//! (colours, font sizes, comments, suggestions) survives next to an edit.
//! Content the editor could not rebuild is never deleted.
//!
//! Requests are in execution order. Text edits run from the end of the document
//! to the start so that each one leaves the earlier indexes alone.

use crate::doc::*;
use crate::gdoc::CODE_FONT;
use crate::intern;
use serde_json::{json, Map, Value};
use similar::{capture_diff_slices, Algorithm, DiffOp};
use std::ops::Range;

/// The body's first character. Index 0 is the opening section break.
pub const BODY_START: u32 = 1;

/// Past this many changed characters in one go, stop looking for a fine diff.
const FINE_DIFF_LIMIT: usize = 6000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mask {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Req {
    Delete(Range<u32>),
    Insert { at: u32, text: String },
    ParaKind(Range<u32>, ParaKind),
    TextStyle(Range<u32>, Style, Mask),
    DeleteBullets(Range<u32>),
    ResetIndent(Range<u32>),
    CreateBullets(Range<u32>, ListKind),
}

impl Req {
    /// The request, aimed at one tab.
    pub fn to_json(&self, tab: &str) -> Value {
        let r = |r: &Range<u32>| json!({ "startIndex": r.start, "endIndex": r.end, "tabId": tab });
        match self {
            Req::Delete(x) => json!({ "deleteContentRange": { "range": r(x) } }),
            Req::Insert { at, text } => {
                json!({ "insertText": { "location": { "index": at, "tabId": tab }, "text": text } })
            }
            Req::ParaKind(x, k) => {
                let name = match k {
                    ParaKind::Normal => "NORMAL_TEXT".into(),
                    ParaKind::Title => "TITLE".into(),
                    ParaKind::Subtitle => "SUBTITLE".into(),
                    ParaKind::Heading(n) => format!("HEADING_{n}"),
                };
                json!({ "updateParagraphStyle": {
                    "range": r(x),
                    "paragraphStyle": { "namedStyleType": name },
                    "fields": "namedStyleType",
                }})
            }
            Req::TextStyle(x, s, m) => {
                // A field named in the mask but absent from the style goes back
                // to what the paragraph inherits, which is what "not bold" means.
                let mut style = Map::new();
                let mut fields = vec![];
                for (masked, on, name) in [
                    (m.bold, s.bold, "bold"),
                    (m.italic, s.italic, "italic"),
                    (m.underline, s.underline, "underline"),
                    (m.strike, s.strike, "strikethrough"),
                ] {
                    if masked {
                        fields.push(name);
                        if on {
                            style.insert(name.into(), json!(true));
                        }
                    }
                }
                if m.code {
                    fields.push("weightedFontFamily");
                    if s.code {
                        style.insert("weightedFontFamily".into(), json!({ "fontFamily": CODE_FONT }));
                    }
                }
                if m.link {
                    fields.push("link");
                    if let Some(l) = &s.link {
                        let part = l.strip_prefix('#').and_then(|l| l.split_once('='));
                        let inner = |rest: &str| {
                            let (id, at) = rest.split_once("&tab=").unwrap_or((rest, tab));
                            json!({ "id": id, "tabId": at })
                        };
                        let link = match part {
                            Some(("heading", rest)) => json!({ "heading": inner(rest) }),
                            Some(("bookmark", rest)) => json!({ "bookmark": inner(rest) }),
                            Some(("tab", id)) => json!({ "tabId": id }),
                            _ => json!({ "url": l }),
                        };
                        style.insert("link".into(), link);
                    }
                }
                json!({ "updateTextStyle": {
                    "range": r(x), "textStyle": style, "fields": fields.join(","),
                }})
            }
            Req::DeleteBullets(x) => json!({ "deleteParagraphBullets": { "range": r(x) } }),
            Req::ResetIndent(x) => json!({ "updateParagraphStyle": {
                "range": r(x), "paragraphStyle": {}, "fields": "indentStart,indentFirstLine",
            }}),
            Req::CreateBullets(x, k) => json!({ "createParagraphBullets": {
                "range": r(x),
                "bulletPreset": match k {
                    ListKind::Bullet => "BULLET_DISC_CIRCLE_SQUARE",
                    ListKind::Number => "NUMBERED_DECIMAL_ALPHA_ROMAN",
                    ListKind::Check => "BULLET_CHECKBOX",
                },
            }}),
        }
    }
}

/// What happens to one cell. `b` indexes the base cells, `t` the target's.
#[derive(Clone, Copy, Debug)]
enum Item {
    Keep(usize, usize),
    /// Not in the target, but it has to stay.
    Extra(usize),
    Del(usize),
    Ins(usize),
}

pub fn plan(base: &Doc, target: &Doc) -> Vec<Req> {
    if base == target {
        return vec![];
    }
    let b = base.cells();
    let t = recreate_chips(base, target);
    let mut items = align(&b, &t);
    fix_boundaries(&mut items, &b, &t);
    insertions_first(&mut items);

    let mut reqs = text_edits(&items, &b, &t);
    let result = outcome(&items, &b, &t);
    paragraph_kinds(&result, &mut reqs);
    text_styles(&result, &mut reqs);
    bullets(&result, &mut reqs);
    reqs
}

/// Where the caret at cell `at` of `old` belongs in `new`, so that it stays in
/// its words when someone else's edits arrive around it.
pub fn follow(old: &Doc, new: &Doc, at: usize) -> usize {
    let (b, t) = (old.cells(), new.cells());
    align(&b, &t)
        .into_iter()
        .find_map(|i| match i {
            Item::Keep(b, t) if b >= at => Some(t),
            _ => None,
        })
        .unwrap_or(t.len().saturating_sub(1))
}

/// A link chip that was cut and pasted elsewhere comes back as a normal link.
fn recreate_chips(base: &Doc, target: &Doc) -> Vec<Cell> {
    let mut left: Vec<Atom> =
        base.cells().into_iter().filter_map(|c| if let Cell::Atom(a) = c { Some(a) } else { None }).collect();
    let mut out = vec![];
    for c in target.cells() {
        if let Cell::Atom(a) = &c {
            if let Some(i) = left.iter().position(|x| x == a) {
                left.swap_remove(i);
            } else if a.link.is_some() {
                let style = Style { link: a.link.clone(), ..Default::default() };
                out.extend(a.label.chars().map(|c| Cell::Ch(c, style.clone())));
                continue;
            }
        }
        out.push(c);
    }
    out
}

/// Images and tables first: they cannot be moved, so text has to be arranged
/// around them. Then whole paragraphs, so an untouched one is never cut up.
/// Then characters.
fn align(b: &[Cell], t: &[Cell]) -> Vec<Item> {
    let objects = |cells: &[Cell]| -> Vec<usize> {
        (0..cells.len()).filter(|&i| cells[i].is_protected()).collect()
    };
    let (ob, ot) = (objects(b), objects(t));
    let keys = |at: &[usize], cells: &[Cell]| at.iter().map(|&i| cells[i].content()).collect();
    let [kb, kt] = intern([keys(&ob, b), keys(&ot, t)]);
    let mut items = vec![];
    let (mut ib, mut it) = (0, 0);
    for op in capture_diff_slices(Algorithm::Myers, &kb, &kt) {
        if let DiffOp::Equal { old_index, new_index, len } = op {
            for n in 0..len {
                let (jb, jt) = (ob[old_index + n], ot[new_index + n]);
                align_text(b, t, ib..jb, it..jt, &mut items);
                items.push(Item::Keep(jb, jt));
                (ib, it) = (jb + 1, jt + 1);
            }
        }
    }
    align_text(b, t, ib..b.len(), it..t.len(), &mut items);
    arrange(items, b, t)
}

fn align_text(b: &[Cell], t: &[Cell], rb: Range<usize>, rt: Range<usize>, items: &mut Vec<Item>) {
    let paras = |cells: &[Cell], r: &Range<usize>| {
        let mut out = vec![];
        let mut start = r.start;
        for i in r.clone() {
            if cells[i].is_nl() || cells[i].is_opaque() {
                out.push(start..i + 1);
                start = i + 1;
            }
        }
        if start < r.end {
            out.push(start..r.end);
        }
        out
    };
    let (pb, pt) = (paras(b, &rb), paras(t, &rt));
    let keys = |ps: &[Range<usize>], cells: &[Cell]| -> Vec<Vec<Content>> {
        ps.iter().map(|r| cells[r.clone()].iter().map(Cell::content).collect()).collect()
    };
    let [ib, it] = intern([keys(&pb, b), keys(&pt, t)]);
    let cells_of = |ps: &[Range<usize>], r: Range<usize>, end: usize| {
        let at = |i: usize| ps.get(i).map_or(end, |p| p.start);
        at(r.start)..at(r.end)
    };

    for op in capture_diff_slices(Algorithm::Myers, &ib, &it) {
        let rb = cells_of(&pb, op.old_range(), rb.end);
        let rt = cells_of(&pt, op.new_range(), rt.end);
        if let DiffOp::Equal { .. } = op {
            items.extend(rb.zip(rt).map(|(b, t)| Item::Keep(b, t)));
        } else {
            align_fine(b, t, rb, rt, items);
        }
    }
}

/// Protects objects, drops what cannot be inserted, and puts insertions before
/// the deletions they sit next to.
fn arrange(items: Vec<Item>, b: &[Cell], t: &[Cell]) -> Vec<Item> {
    let mut out = Vec::with_capacity(items.len());
    let (mut ins, mut del) = (vec![], vec![]);
    for it in items {
        match it {
            Item::Ins(i) if t[i].is_protected() || matches!(t[i], Cell::Atom(_)) => {}
            Item::Ins(_) => ins.push(it),
            Item::Del(i) if !b[i].is_protected() => del.push(it),
            other => {
                out.append(&mut ins);
                out.append(&mut del);
                out.push(match other {
                    Item::Del(i) => Item::Extra(i),
                    k => k,
                });
            }
        }
    }
    out.append(&mut ins);
    out.append(&mut del);
    out
}

fn align_fine(b: &[Cell], t: &[Cell], mut rb: Range<usize>, mut rt: Range<usize>, items: &mut Vec<Item>) {
    let same = |i: usize, j: usize| b[i].content() == t[j].content();
    while !rb.is_empty() && !rt.is_empty() && same(rb.start, rt.start) {
        items.push(Item::Keep(rb.start, rt.start));
        rb.start += 1;
        rt.start += 1;
    }
    let (eb, et) = (rb.end, rt.end);
    while !rb.is_empty() && !rt.is_empty() && same(rb.end - 1, rt.end - 1) {
        rb.end -= 1;
        rt.end -= 1;
    }
    if rb.is_empty() || rt.is_empty() || rb.len() + rt.len() > FINE_DIFF_LIMIT {
        items.extend(rt.clone().map(Item::Ins));
        items.extend(rb.clone().map(Item::Del));
    } else {
        let content = |c: &[Cell]| c.iter().map(Cell::content).collect::<Vec<_>>();
        let [ib, it] = intern([content(&b[rb.clone()]), content(&t[rt.clone()])]);
        for op in capture_diff_slices(Algorithm::Myers, &ib, &it) {
            let old = op.old_range().map(|i| i + rb.start);
            let new = op.new_range().map(|i| i + rt.start);
            if let DiffOp::Equal { .. } = op {
                items.extend(old.zip(new).map(|(b, t)| Item::Keep(b, t)));
            } else {
                items.extend(new.map(Item::Ins));
                items.extend(old.map(Item::Del));
            }
        }
    }
    items.extend((rb.end..eb).zip(rt.end..et).map(|(b, t)| Item::Keep(b, t)));
}

/// Docs refuses to delete the newline before a table or at the very end, and
/// refuses to insert text right in front of a table or after the last newline.
/// In both cases the same result can be reached by using the newline before.
fn fix_boundaries(items: &mut Vec<Item>, b: &[Cell], t: &[Cell]) {
    let walled = |i: usize| b.get(i + 1).is_none_or(Cell::is_opaque);

    for i in 0..items.len() {
        let Item::Del(nl) = items[i] else { continue };
        if !b[nl].is_nl() || !walled(nl) {
            continue;
        }
        let prev = (0..i).rev().find(|&j| !matches!(items[j], Item::Del(_)));
        items[i] = match prev.map(|j| (j, items[j])) {
            Some((j, Item::Keep(b0, t0))) if b[b0].is_nl() => {
                items[j] = Item::Del(b0);
                Item::Keep(nl, t0)
            }
            Some((j, Item::Ins(t0))) if t[t0].is_nl() => {
                items[j] = Item::Del(usize::MAX);
                Item::Keep(nl, t0)
            }
            _ => Item::Extra(nl),
        };
    }
    items.retain(|i| !matches!(i, Item::Del(usize::MAX)));

    let mut i = 0;
    while i < items.len() {
        let start = i;
        while i < items.len() && matches!(items[i], Item::Ins(_)) {
            i += 1;
        }
        if i == start {
            i += 1;
            continue;
        }
        let at_wall = match items.get(i) {
            None => true,
            Some(Item::Keep(n, _) | Item::Extra(n)) => b[*n].is_opaque(),
            _ => false,
        };
        if !at_wall {
            continue;
        }
        let Some(p) = start.checked_sub(1) else {
            items.drain(start..i);
            i = start;
            continue;
        };
        match items[p] {
            Item::Keep(nl, t0) if b[nl].is_nl() => {
                let Item::Ins(last) = items[i - 1] else { unreachable!() };
                if t[last].is_nl() {
                    // "¶ + text¶" is the same as "¶text + ¶".
                    items[p] = Item::Ins(t0);
                    items[i - 1] = Item::Keep(nl, last);
                } else {
                    items[p..i].rotate_left(1);
                }
            }
            Item::Extra(nl) if b[nl].is_nl() => items[p..i].rotate_left(1),
            _ => {
                items.drain(start..i);
                i = start;
            }
        }
    }
}

/// Deletions run before the insertion next to them; `outcome` reads backwards
/// and counts on that order.
fn insertions_first(items: &mut [Item]) {
    for run in items.split_mut(|i| matches!(i, Item::Keep(..) | Item::Extra(_))) {
        run.sort_by_key(|i| matches!(i, Item::Del(_)));
    }
}

fn text_edits(items: &[Item], b: &[Cell], t: &[Cell]) -> Vec<Req> {
    let mut starts = Vec::with_capacity(b.len() + 1);
    let mut at = BODY_START;
    for c in b {
        starts.push(at);
        at += c.len16();
    }
    starts.push(at);

    let mut reqs = vec![];
    let mut pos = 0; // the next base cell
    let mut i = 0;
    while i < items.len() {
        let from = pos;
        let mut text = String::new();
        while let Some(it) = items.get(i) {
            match it {
                Item::Ins(n) => match &t[*n] {
                    Cell::Ch(c, _) => text.push(*c),
                    Cell::Nl(_) => text.push('\n'),
                    _ => {}
                },
                Item::Del(n) => pos = n + 1,
                _ => break,
            }
            i += 1;
        }
        // Reversed below: the deletion runs first, then the insertion.
        if !text.is_empty() {
            reqs.push(Req::Insert { at: starts[from], text });
        }
        if pos > from {
            reqs.push(Req::Delete(starts[from]..starts[pos]));
        }
        if let Some(Item::Keep(n, _) | Item::Extra(n)) = items.get(i) {
            pos = n + 1;
            i += 1;
        }
    }
    reqs.reverse();
    reqs
}

/// A cell of the document once the text edits have run.
struct After<'a> {
    want: &'a Cell,
    /// The formatting it is expected to have by then, if that is certain.
    was: Option<&'a Cell>,
    inserted: bool,
    start: u32,
}

impl After<'_> {
    fn end(&self) -> u32 {
        self.start + self.want.len16()
    }
}

fn outcome<'a>(items: &[Item], b: &'a [Cell], t: &'a [Cell]) -> Vec<After<'a>> {
    let mut out: Vec<After> = vec![];
    // Backwards, because a new paragraph copies the one it is split from.
    let mut para: Option<&Cell> = None;
    let mut last_nl: Option<usize> = None;
    for it in items.iter().rev() {
        match *it {
            Item::Keep(n, _) | Item::Extra(n) => {
                let want = if let Item::Keep(_, k) = *it { &t[k] } else { &b[n] };
                if b[n].is_nl() {
                    para = Some(&b[n]);
                    last_nl = Some(out.len());
                } else if b[n].is_opaque() {
                    para = None;
                    last_nl = None;
                }
                out.push(After { want, was: Some(&b[n]), inserted: false, start: 0 });
            }
            Item::Ins(k) => {
                if t[k].is_nl() {
                    last_nl = Some(out.len());
                }
                let was = if t[k].is_nl() { para } else { None };
                out.push(After { want: &t[k], was, inserted: true, start: 0 });
            }
            Item::Del(n) => {
                // Two paragraphs merge. Docs does not say whose style wins.
                if b[n].is_nl() && para.is_some_and(|p| *p != b[n]) {
                    para = None;
                    if let Some(i) = last_nl {
                        out[i].was = None;
                    }
                }
            }
        }
    }
    out.reverse();
    let mut at = BODY_START;
    for a in &mut out {
        a.start = at;
        at = a.end();
    }
    out
}

fn text_styles(cells: &[After], reqs: &mut Vec<Req>) {
    // One insertion can span paragraphs, and all of it takes after the text
    // that was next to the place it went in.
    let near_code = |i: usize| {
        let before = cells[..i].iter().rev().find(|a| !a.inserted);
        let after = cells[i..].iter().find(|a| !a.inserted);
        [before, after].into_iter().flatten().any(|a| matches!(a.was, Some(Cell::Ch(_, s)) if s.code))
    };
    let mut run: Option<(Range<u32>, Style, Mask)> = None;
    let mut new_near_code = None;
    for (i, a) in cells.iter().enumerate() {
        let next = match (a.want, a.was) {
            (Cell::Ch(_, s), Some(Cell::Ch(_, w))) => {
                new_near_code = None;
                let link = s.link != w.link;
                Some((s, Mask {
                    bold: s.bold != w.bold,
                    italic: s.italic != w.italic,
                    underline: s.underline != w.underline,
                    strike: s.strike != w.strike,
                    code: s.code != w.code,
                    link,
                }))
            }
            (Cell::Ch(_, s), _) => {
                // New text takes after its neighbour, so say what it should be.
                // The font is only reset when that neighbour is code, or a doc
                // set in Georgia would get new words in Arial.
                let near = *new_near_code.get_or_insert_with(|| near_code(i));
                Some((s, Mask {
                    bold: true,
                    italic: true,
                    // Docs underlines a link by itself; leave that to it.
                    underline: s.link.is_none(),
                    strike: true,
                    code: s.code || near,
                    link: true,
                }))
            }
            _ => {
                if !a.inserted {
                    new_near_code = None;
                }
                None
            }
        };
        let next = next.filter(|(_, m)| *m != Mask::default());
        if let (Some((r, s, m)), Some((s2, m2))) = (&mut run, &next) {
            if r.end == a.start && s == *s2 && m == m2 {
                r.end = a.end();
                continue;
            }
        }
        if let Some((r, s, m)) = run.take() {
            reqs.push(Req::TextStyle(r, s, m));
        }
        run = next.map(|(s, m)| (a.start..a.end(), s.clone(), m));
    }
    if let Some((r, s, m)) = run {
        reqs.push(Req::TextStyle(r, s, m));
    }
}

struct ParaAfter {
    range: Range<u32>,
    want: ParaStyle,
    was: Option<ParaStyle>,
}

fn paragraphs(cells: &[After]) -> Vec<ParaAfter> {
    let mut out = vec![];
    let mut start = BODY_START;
    for a in cells {
        match a.want {
            Cell::Nl(want) => {
                let was = match a.was {
                    Some(Cell::Nl(w)) => Some(*w),
                    _ => None,
                };
                out.push(ParaAfter { range: start..a.end(), want: *want, was });
                start = a.end();
            }
            Cell::Opaque(_) => start = a.end(),
            _ => {}
        }
    }
    out
}

fn paragraph_kinds(cells: &[After], reqs: &mut Vec<Req>) {
    for p in paragraphs(cells) {
        if p.was.is_none_or(|w| w.kind != p.want.kind) {
            if let Some(Req::ParaKind(r, k)) = reqs.last_mut() {
                if *k == p.want.kind && r.end == p.range.start {
                    r.end = p.range.end;
                    continue;
                }
            }
            reqs.push(Req::ParaKind(p.range, p.want.kind));
        }
    }
}

/// Lists are redone a whole list at a time so that they stay one list. The
/// nesting level is given as leading tabs, which Docs then removes again, so
/// each list leaves the indexes as it found them.
fn bullets(cells: &[After], reqs: &mut Vec<Req>) {
    let paras = paragraphs(cells);
    let kind = |p: &ParaAfter| p.want.list.map(|(k, _)| k);
    let mut lists: Vec<&[ParaAfter]> = vec![];
    let mut i = 0;
    while i < paras.len() {
        let mut j = i + 1;
        while j < paras.len()
            && kind(&paras[j]) == kind(&paras[i])
            && paras[j - 1].range.end == paras[j].range.start
        {
            j += 1;
        }
        lists.push(&paras[i..j]);
        i = j;
    }
    for list in lists.into_iter().rev() {
        let changed = |p: &&ParaAfter| p.was.is_none_or(|w| w.list != p.want.list);
        let whole = list[0].range.start..list[list.len() - 1].range.end;
        let Some(kind) = kind(&list[0]) else {
            for p in list.iter().filter(changed) {
                reqs.push(Req::DeleteBullets(p.range.clone()));
                reqs.push(Req::ResetIndent(p.range.clone()));
            }
            continue;
        };
        if !list.iter().any(|p| changed(&p)) {
            continue;
        }
        if list.iter().any(|p| p.was.is_none_or(|w| w.list.is_some())) {
            reqs.push(Req::DeleteBullets(whole.clone()));
        }
        reqs.push(Req::ResetIndent(whole.clone()));
        let mut tabs = 0;
        for p in list.iter().rev() {
            let level = p.want.list.map_or(0, |(_, l)| l) as u32;
            if level > 0 {
                tabs += level;
                reqs.push(Req::Insert { at: p.range.start, text: "\t".repeat(level as usize) });
            }
        }
        reqs.push(Req::CreateBullets(whole.start..whole.end + tabs, kind));
    }
}
