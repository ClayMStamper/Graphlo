//! Three-way merge, for when a doc was edited in Google Docs while it was also
//! being edited here.

use crate::doc::*;
use crate::intern;
use similar::{capture_diff_slices, Algorithm, DiffOp};
use std::hash::Hash;
use std::ops::Range;

enum Chunk {
    /// Start in base, mine and theirs, then the length.
    Same(usize, usize, usize, usize),
    Differ(Range<usize>, Range<usize>, Range<usize>),
}

fn diff3<K: Eq + Hash>(base: Vec<K>, mine: Vec<K>, theirs: Vec<K>) -> Vec<Chunk> {
    let [b, m, t] = intern([base, mine, theirs]);
    let matches = |other: &[u32]| {
        let mut map = vec![None; b.len()];
        for op in capture_diff_slices(Algorithm::Myers, &b, other) {
            if let DiffOp::Equal { old_index, new_index, len } = op {
                (0..len).for_each(|i| map[old_index + i] = Some(new_index + i));
            }
        }
        map
    };
    let (mm, mt) = (matches(&m), matches(&t));
    let mut out = vec![];
    let (mut ib, mut im, mut it) = (0, 0, 0);
    let mut i = 0;
    while i < b.len() {
        let (Some(jm), Some(jt)) = (mm[i], mt[i]) else {
            i += 1;
            continue;
        };
        if i > ib || jm > im || jt > it {
            out.push(Chunk::Differ(ib..i, im..jm, it..jt));
        }
        let mut n = 1;
        while i + n < b.len() && mm[i + n] == Some(jm + n) && mt[i + n] == Some(jt + n) {
            n += 1;
        }
        out.push(Chunk::Same(i, jm, jt, n));
        i += n;
        (ib, im, it) = (i, jm + n, jt + n);
    }
    if ib < b.len() || im < m.len() || it < t.len() {
        out.push(Chunk::Differ(ib..b.len(), im..m.len(), it..t.len()));
    }
    out
}

/// Both sets of changes to `base`. Where they truly collide, both stay.
pub fn merge(base: &Doc, mine: &Doc, theirs: &Doc) -> Doc {
    if mine == base || mine == theirs {
        return theirs.clone();
    }
    if theirs == base {
        return mine.clone();
    }
    let (b, m, t) = (&base.blocks, &mine.blocks, &theirs.blocks);
    let mut out = vec![];
    for c in diff3(b.iter().collect(), m.iter().collect(), t.iter().collect()) {
        match c {
            Chunk::Same(_, _, i, n) => out.extend_from_slice(&t[i..i + n]),
            Chunk::Differ(rb, rm, rt) => {
                let (b, m, t) = (&b[rb], &m[rm], &t[rt]);
                if m == b {
                    out.extend_from_slice(t);
                } else if t == b || m == t {
                    out.extend_from_slice(m);
                } else {
                    out.extend(merge_text(b, m, t));
                }
            }
        }
    }
    if out.is_empty() {
        return Doc::empty();
    }
    Doc { blocks: out }
}

/// Splits into words, so that a merge never shuffles letters together.
fn words(blocks: &[Block]) -> Vec<Vec<Cell>> {
    let mut cells = vec![];
    blocks.iter().for_each(|b| b.cells(&mut cells));
    let wordy = |c: &Cell| matches!(c, Cell::Ch(c, _) if c.is_alphanumeric());
    let mut out: Vec<Vec<Cell>> = vec![];
    for c in cells {
        match out.last_mut() {
            Some(w) if wordy(&c) && wordy(&w[0]) => w.push(c),
            _ => out.push(vec![c]),
        }
    }
    out
}

fn merge_text(b: &[Block], m: &[Block], t: &[Block]) -> Vec<Block> {
    let (b, m, t) = (words(b), words(m), words(t));
    let keys = |ws: &[Vec<Cell>]| -> Vec<Vec<Content>> {
        ws.iter().map(|w| w.iter().map(Cell::content).collect()).collect()
    };
    let mut out: Vec<Cell> = vec![];
    for c in diff3(keys(&b), keys(&m), keys(&t)) {
        match c {
            Chunk::Same(ib, im, it, n) => {
                for i in 0..n {
                    let (b, m, t) = (&b[ib + i], &m[im + i], &t[it + i]);
                    for ((b, m), t) in b.iter().zip(m).zip(t) {
                        out.push(if m != b { m.clone() } else { t.clone() });
                    }
                }
            }
            Chunk::Differ(rb, rm, rt) => {
                let (kb, km, kt) = (keys(&b[rb]), keys(&m[rm.clone()]), keys(&t[rt.clone()]));
                if km == kb {
                    out.extend(t[rt].iter().flatten().cloned());
                } else if kt == kb {
                    out.extend(m[rm].iter().flatten().cloned());
                } else {
                    // Both, but what they have in common only once. Our own
                    // words can come back to us as theirs: when a save went
                    // through and only its answer was lost.
                    let [ikt, ikm] = intern([kt, km]);
                    for op in capture_diff_slices(Algorithm::Myers, &ikt, &ikm) {
                        out.extend(t[rt.clone()][op.old_range()].iter().flatten().cloned());
                        if !matches!(op, DiffOp::Equal { .. }) {
                            out.extend(m[rm.clone()][op.new_range()].iter().flatten().cloned());
                        }
                    }
                }
            }
        }
    }
    Doc::from_cells(out).blocks
}
