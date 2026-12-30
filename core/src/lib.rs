//! Everything in Graphlo that does not need a browser or a network.

pub mod assist;
pub mod comments;
pub mod doc;
pub mod gdoc;
pub mod graph;
pub mod merge;
pub mod sync;
pub mod thread;
pub mod tree;

use std::collections::HashMap;
use std::hash::Hash;

/// Give equal items equal small numbers, across several sequences, so that any
/// `Eq + Hash` type can be diffed.
pub(crate) fn intern<K: Eq + Hash, const N: usize>(seqs: [Vec<K>; N]) -> [Vec<u32>; N] {
    let mut ids: HashMap<K, u32> = HashMap::new();
    seqs.map(|seq| {
        seq.into_iter()
            .map(|k| {
                let next = ids.len() as u32;
                *ids.entry(k).or_insert(next)
            })
            .collect()
    })
}
