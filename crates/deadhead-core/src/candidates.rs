//! What a file can reference across the boundary: per name, the definitions it reaches,
//! read anywhere in the file or only where a lexically scoped alias or import holds.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use crate::linkage::Visible;

/// One candidate a name reaches in a file where that depends on where the file reads it: the
/// definition, the byte range of the file it holds over, and the alias binding the name's
/// first component, an index into [`ScopedVisible::bindings`], or `None` for an import or a
/// module named in full.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub def: usize,
    pub holds: Range<usize>,
    pub binding: Option<usize>,
}

/// An alias: the name it binds, the module it binds it to and the byte range of the file it
/// holds over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub name: String,
    pub module: String,
    pub holds: Range<usize>,
}

/// A file's cross-file candidates by name, each with where in the file it holds, and the
/// aliases the file binds. Where an alias of a name's first component holds, the name means
/// only what the latest such alias binds, though that may be nothing in the corpus.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScopedVisible {
    pub names: BTreeMap<String, Vec<Seen>>,
    pub bindings: Vec<Binding>,
    pub separator: &'static str,
}

impl ScopedVisible {
    /// The latest-starting alias of `name` holding at byte `at`, as an index into
    /// [`Self::bindings`].
    pub fn binding_at(&self, name: &str, at: usize) -> Option<usize> {
        self.bindings
            .iter()
            .enumerate()
            .filter(|(_, b)| b.name == name && b.holds.contains(&at))
            .max_by_key(|&(i, b)| (b.holds.start, i))
            .map(|(i, _)| i)
    }

    /// Records that `name` reaches `def` over `holds`, through the alias `binding` if any.
    pub fn see(&mut self, name: String, def: usize, holds: Range<usize>, binding: Option<usize>) {
        self.names.entry(name).or_default().push(Seen {
            def,
            holds,
            binding,
        });
    }

    fn at(&self, name: &str, at: usize) -> Vec<usize> {
        let first = name.split(self.separator).next().unwrap_or(name);
        let binding = self.binding_at(first, at);
        let mut kept = BTreeSet::new();
        self.names
            .get(name)
            .into_iter()
            .flatten()
            .filter(|s| s.binding == binding && s.holds.contains(&at))
            .map(|s| s.def)
            .filter(|&di| kept.insert(di))
            .collect()
    }
}

/// A file's cross-file candidates: by name alone, or by name and where the file reads it,
/// for a language whose aliases and imports hold lexically.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileCandidates {
    Flat(Visible),
    Scoped(ScopedVisible),
}

impl FileCandidates {
    /// The candidates a reference to `name` starting at byte `at` reaches.
    pub fn at(&self, name: &str, at: usize) -> Vec<usize> {
        match self {
            Self::Flat(names) => names.get(name).cloned().unwrap_or_default(),
            Self::Scoped(scoped) => scoped.at(name, at),
        }
    }

    /// The candidates `name` reaches somewhere in the file.
    pub fn anywhere(&self, name: &str) -> Vec<usize> {
        match self {
            Self::Flat(names) => names.get(name).cloned().unwrap_or_default(),
            Self::Scoped(scoped) => {
                let mut kept = BTreeSet::new();
                scoped
                    .names
                    .get(name)
                    .into_iter()
                    .flatten()
                    .map(|s| s.def)
                    .filter(|&di| kept.insert(di))
                    .collect()
            }
        }
    }

    /// Every definition the file sees under some name.
    pub fn seen(&self) -> BTreeSet<usize> {
        match self {
            Self::Flat(names) => names.values().flatten().copied().collect(),
            Self::Scoped(scoped) => scoped.names.values().flatten().map(|s| s.def).collect(),
        }
    }
}
