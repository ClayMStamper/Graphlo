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
use std::collections::HashSet;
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
    pub script: bool,
    pub caps: bool,
    pub link: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Req {
    Delete(Range<u32>),
    Insert { at: u32, text: String },
    /// An image, by the key it has in the target.
    Image { at: u32, key: String, uri: String, size: (f64, f64) },
    ParaKind(Range<u32>, ParaKind),
    ParaAlign(Range<u32>, Align),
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
            Req::Image { at, uri, size: (w, h), .. } => {
                let points = |m: &f64| json!({ "magnitude": m, "unit": "PT" });
                json!({ "insertInlineImage": {
                    "location": { "index": at, "tabId": tab },
                    "uri": uri,
                    "objectSize": { "width": points(w), "height": points(h) },
                }})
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
            Req::ParaAlign(x, a) => {
                let mut style = Map::new();
                let name = match a {
                    Align::Start => None,
                    Align::Center => Some("CENTER"),
                    Align::End => Some("END"),
                    Align::Justify => Some("JUSTIFIED"),
                };
                style.extend(name.map(|n| ("alignment".into(), json!(n))));
                json!({ "updateParagraphStyle": {
                    "range": r(x), "paragraphStyle": style, "fields": "alignment",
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
                    (m.caps, s.caps, "smallCaps"),
                ] {
                    if masked {
                        fields.push(name);
                        if on {
                            style.insert(name.into(), json!(true));
                        }
                    }
                }
                if m.script {
                    fields.push("baselineOffset");
                    let name = match s.script {
                        Script::None => None,
                        Script::Super => Some("SUPERSCRIPT"),
                        Script::Sub => Some("SUBSCRIPT"),
                    };
                    style.extend(name.map(|n| ("baselineOffset".into(), json!(n))));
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

/// `gone` has the keys of images that were deleted on purpose. Any other that
/// is not in the target stays where it was.
pub fn plan(base: &Doc, target: &Doc, gone: &HashSet<String>) -> Vec<Req> {
    if base == target {
        return vec![];
    }
    let t = recreate_chips(base, target);
    let (mut reqs, b) = place_images(base.cells(), &t, gone);
    let items = arranged(&b, &t);
    reqs.extend(text_edits(&items, &b, &t));
    let result = outcome(&items, &b, &t);
    paragraph_kinds(&result, &mut reqs);
    alignments(&result, &mut reqs);
    text_styles(&result, &mut reqs);
    bullets(&result, &mut reqs);
    reqs
}

fn arranged(b: &[Cell], t: &[Cell]) -> Vec<Item> {
    let mut items = align(b, t);
    fix_boundaries(&mut items, b, t);
    insertions_first(&mut items);
    items
}

/// The target, but with every image where it was. For when Google does not
/// take one.
pub fn without_images(base: &Doc, target: &Doc) -> Doc {
    let letters = |d: &Doc| -> Vec<Cell> { d.cells().into_iter().filter(|c| !c.can_move() && !c.is_nl()).collect() };
    if letters(base) == letters(target) {
        return base.clone();
    }
    let (b, t) = (base.cells(), recreate_chips(base, target));
    // A line that was made for an image goes with it.
    let still = stay_put(&b, &t);
    let made = |b: &Block| match b {
        Block::Para(p) if !p.inlines.is_empty() => {
            p.inlines.iter().all(|i| matches!(i, Inline::Atom(a) if a.can_move() && !still.contains(&Content::Obj(a.key.clone()))))
        }
        _ => false,
    };
    let mut kept = Doc::from_cells(t);
    kept.blocks.retain(|b| !made(b));
    let mut t = kept.cells();
    t.retain(|c| !c.can_move());
    Doc::from_cells(outcome(&arranged(&b, &t), &b, &t).into_iter().map(|a| a.want.clone()))
}

/// Google Docs cannot move an image. So it is inserted again at the new place,
/// and only then deleted at the old one. All else is arranged around it later.
/// Returns the requests, and the cells once they have run.
fn place_images(b: Vec<Cell>, t: &[Cell], gone: &HashSet<String>) -> (Vec<Req>, Vec<Cell>) {
    #[derive(Clone, Copy, PartialEq)]
    enum Is {
        Staying,
        Leaving,
        New,
    }
    let still = stay_put(&b, t);
    // What the server says of an image counts more than what we remember.
    let stuck: HashSet<Content> =
        b.iter().filter(|c| c.is_protected() && !c.can_move()).map(Cell::content).collect();
    let moves = |c: &Cell| c.can_move() && !still.contains(&c.content()) && !stuck.contains(&c.content());
    let there: HashSet<Content> = t.iter().map(Cell::content).collect();
    let is = |c: &Cell| match c {
        Cell::Atom(a) if moves(c) && (there.contains(&c.content()) || gone.contains(&a.key)) => Is::Leaving,
        _ => Is::Staying,
    };
    let mut now: Vec<(Cell, Is)> = b.into_iter().map(|c| { let i = is(&c); (c, i) }).collect();

    let rest: Vec<Cell> = now.iter().filter(|c| c.1 == Is::Staying).map(|c| c.0.clone()).collect();
    let others: Vec<Cell> = t.iter().filter(|c| !moves(c)).cloned().collect();
    let index = |now: &[(Cell, Is)], i: usize| BODY_START + now[..i].iter().map(|c| c.0.len16()).sum::<u32>();
    let mut reqs = vec![];
    let mut no_room = HashSet::new();
    let mut items = None;
    let mut before = 0; // How many of `others` come before this one.
    for c in t {
        let a = match c {
            Cell::Atom(a) if moves(c) => a,
            _ => {
                before += 1;
                continue;
            }
        };
        let items = items.get_or_insert_with(|| align(&rest, &others));
        let after = items.iter().rev().find_map(|i| match i {
            Item::Keep(b, t) if *t < before => Some(b + 1),
            _ => None,
        });
        let mut to = after.unwrap_or(0);
        if rest.get(to).is_none_or(Cell::is_opaque) && to > 0 && rest[to - 1].is_nl() {
            to -= 1; // Not right before a table, but at the end of the line above it.
        }
        let place = now.iter().enumerate().filter(|(_, c)| c.1 == Is::Staying).nth(to).map(|(i, _)| i);
        let place = place.filter(|&i| !now[i].0.is_opaque());
        if let (Some(at), Some(uri), Some(size)) = (place, a.image.clone(), a.size) {
            reqs.push(Req::Image { at: index(&now, at), key: a.key.clone(), uri, size });
            now.insert(at, (Cell::Atom(Atom { len: 1, ..a.clone() }), Is::New));
        } else {
            no_room.insert(c.content());
        }
    }
    while let Some(i) = now.iter().rposition(|c| c.1 == Is::Leaving && !no_room.contains(&c.0.content())) {
        let at = index(&now, i);
        reqs.push(Req::Delete(at..at + now[i].0.len16()));
        now.remove(i);
    }
    (reqs, now.into_iter().map(|c| c.0).collect())
}

/// The images that did not move: no text that is still there went from one side
/// of them to the other.
fn stay_put(b: &[Cell], t: &[Cell]) -> HashSet<Content> {
    let split = |cells: &[Cell]| {
        let (mut rest, mut images) = (vec![], vec![]);
        for c in cells {
            if c.can_move() {
                images.push((c.content(), rest.len()));
            } else {
                rest.push(c.clone());
            }
        }
        (rest, images)
    };
    let ((rb, ib), (rt, it)) = (split(b), split(t));
    if ib.is_empty() {
        return HashSet::new();
    }
    let kept: Vec<(usize, usize)> =
        align(&rb, &rt).into_iter().filter_map(|i| if let Item::Keep(b, t) = i { Some((b, t)) } else { None }).collect();
    let letters = |c: &[Cell]| c.iter().filter(|c| !c.is_nl()).count();
    let same = kept.iter().filter(|k| !rb[k.0].is_nl()).count();
    let edited = same < letters(&rb) || same < letters(&rt);
    // Rewritten text has some letters in common by chance.
    let few = if edited { 8 } else { 1 };
    let stays = |(key, at): &(Content, usize)| {
        let to = it.iter().find(|i| i.0 == *key).map(|i| i.1);
        // What cannot be moved settles it.
        let weight = |k: &&(usize, usize)| if rb[k.0].is_protected() { few } else { 1 };
        to.is_some_and(|to| kept.iter().filter(|k| (k.0 < *at) != (k.1 < to)).map(|k| weight(&k)).sum::<usize>() < few)
    };
    let mine: Vec<Content> = ib.iter().filter(|i| stays(i)).map(|i| i.0.clone()).collect();
    let theirs: Vec<Content> = it.into_iter().map(|i| i.0).filter(|k| mine.contains(k)).collect();
    // And they are still in the same order.
    let [km, kt] = intern([mine.clone(), theirs]);
    let ops = capture_diff_slices(Algorithm::Myers, &km, &kt);
    ops.iter().filter(|o| matches!(o, DiffOp::Equal { .. })).flat_map(|o| mine[o.old_range()].to_vec()).collect()
}

/// Images that are at a new place in `theirs` under a new name. That is what is
/// left of a move, whoever made it: old and new key.
pub fn renamed(base: &Doc, theirs: &Doc) -> Vec<(String, String)> {
    let keys = |d: &Doc| -> HashSet<String> { d.atoms().map(|a| a.key.clone()).collect() };
    let (kb, kt) = (keys(base), keys(theirs));
    let list = |d: &Doc, not: &HashSet<String>| -> Vec<Atom> {
        d.atoms().filter(|a| a.image.is_some() && !not.contains(&a.key)).cloned().collect()
    };
    let (left, came) = (list(base, &kt), list(theirs, &kb));
    let alike = |a: &Atom, b: &Atom| match (a.size, b.size) {
        (Some(a), Some(b)) => (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0,
        _ => false,
    };
    // Only when there is no doubt which one is which.
    let one = |a: &Atom, of: &[Atom]| of.iter().filter(|b| alike(a, b)).count() == 1;
    let sure = left.iter().filter(|a| one(a, &left) && one(a, &came));
    sure.filter_map(|a| came.iter().find(|b| alike(a, b)).map(|b| (a.key.clone(), b.key.clone()))).collect()
}

/// Where cell number `cell` is for Google Docs.
pub fn index_of(doc: &Doc, cell: usize) -> u32 {
    BODY_START + doc.cells().iter().take(cell).map(Cell::len16).sum::<u32>()
}
/// The cell that has the position `index` in Google Docs.
pub fn cell_at(doc: &Doc, index: u32) -> usize {
    let mut at = BODY_START;
    let cells = doc.cells();
    cells.iter().take_while(|c| { at += c.len16(); at <= index }).count()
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
                    script: s.script != w.script,
                    caps: s.caps != w.caps,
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
                    script: true,
                    caps: true,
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

/// After the kinds, because Docs may reset the rest of a paragraph's style when
/// its kind changes.
fn alignments(cells: &[After], reqs: &mut Vec<Req>) {
    for p in paragraphs(cells) {
        let same = p.was.is_some_and(|w| {
            w.align == p.want.align && (w.kind == p.want.kind || w.align == Align::Start)
        });
        if same {
            continue;
        }
        if let Some(Req::ParaAlign(r, a)) = reqs.last_mut() {
            if *a == p.want.align && r.end == p.range.start {
                r.end = p.range.end;
                continue;
            }
        }
        reqs.push(Req::ParaAlign(p.range, p.want.align));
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
