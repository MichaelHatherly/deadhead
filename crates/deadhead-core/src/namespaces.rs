//! The names a [`LinkageModel::Namespace`] language reaches across files: the types of the
//! namespaces a file declares or opens, wherever their files sit.

use std::collections::{BTreeSet, HashMap};

use crate::digest::FileDigest;
use crate::linkage::{
    CorpusDef, LinkageModel, Visible, is_type_kind, linkage, module_path_of, see,
};
use crate::resolution::unbound_references;

/// The corpus definitions a [`LinkageModel::Namespace`] language reaches by namespace, each
/// keyed by name: each top-level type by the namespace declaring it and corpus-wide, each
/// type's members by that namespace and the type's module path, and the namespaces a
/// `global using` opens in every file.
#[derive(Default)]
pub(crate) struct NamespaceIndex {
    types: HashMap<String, ByName>,
    types_by_name: ByName,
    members: HashMap<Part, ByName>,
    homes: HashMap<usize, Home>,
    global_usings: BTreeSet<String>,
}

/// A type's part in one file: its namespace and its module path.
type Part = (String, Vec<String>);

/// Where a definition is reached from: a top-level type from its namespace, a member from
/// its type's parts.
enum Home {
    Type(String),
    Member(Part),
}

/// Whether `f`'s language links by namespace.
pub(crate) fn links_by_namespace(f: &FileDigest) -> bool {
    linkage(f.language()).is_some_and(|l| l.model == LinkageModel::Namespace)
}

impl NamespaceIndex {
    pub(crate) fn new(files: &[FileDigest], defs: &[CorpusDef]) -> Self {
        let mut index = Self::default();
        for (di, d) in defs.iter().enumerate() {
            let file = &files[d.file];
            if !links_by_namespace(file) {
                continue;
            }
            let namespace = file.linkage().namespace_at(&file.tree().byte_range(d.id));
            // A type's body is its own region, so its module path ends in its own name.
            let owners = match d.module_path.split_last() {
                Some((own, owners)) if is_type_kind(d.kind) && *own == d.name => owners,
                _ => &d.module_path[..],
            };
            if owners.is_empty() {
                if is_type_kind(d.kind) {
                    index.types.entry(namespace.clone()).or_default().add(d, di);
                    index.types_by_name.add(d, di);
                    index.homes.insert(di, Home::Type(namespace));
                }
            } else {
                let key = (namespace, owners.to_vec());
                index.members.entry(key.clone()).or_default().add(d, di);
                index.homes.insert(di, Home::Member(key));
            }
        }
        index.global_usings = files
            .iter()
            .filter(|f| links_by_namespace(f))
            .flat_map(|f| f.linkage().imports())
            .filter(|s| s.global)
            .map(|s| namespace_name(&s.module_name))
            .collect();
        index
    }

    /// The cross-file names a file sees by namespace: the types of the global namespace, of
    /// each namespace it declares and those enclosing it, and of each namespace a `using`
    /// opens, its own or a `global using` anywhere. A file declaring a type sees the members
    /// of the same type in the same namespace elsewhere, the other parts of a partial class.
    ///
    /// A project file can open a namespace in every file, which no source shows, so a name
    /// the file reads that none of those reach takes the same-named types anywhere.
    ///
    /// A file sees only the names it reads or declares, so a namespace many files share
    /// costs each its own names: the other parts of a partial class it declares, and the
    /// names it reads. [`Self::add_reach`] counts who could see each definition.
    pub(crate) fn visible(
        &self,
        files: &[FileDigest],
        defs: &[CorpusDef],
        own: &[usize],
        at: usize,
    ) -> Visible {
        let open = self.opened(&files[at]);
        let types: Vec<&ByName> = open
            .iter()
            .filter_map(|namespace| self.types.get(namespace))
            .collect();
        let parts: Vec<&ByName> = parts_of(&files[at])
            .iter()
            .filter_map(|key| self.members.get(key))
            .collect();
        let read: BTreeSet<String> = unbound_references(&files[at])
            .into_iter()
            .map(|r| r.name)
            .collect();
        let declared = own.iter().map(|&di| defs[di].name.clone());
        let wanted: BTreeSet<String> = read.iter().cloned().chain(declared).collect();
        let mut names = Visible::new();
        for name in wanted {
            let mut homes: Vec<usize> = types
                .iter()
                .chain(&parts)
                .flat_map(|by| by.get(&name))
                .copied()
                .filter(|&di| defs[di].file != at)
                .collect();
            if homes.is_empty() && read.contains(&name) {
                homes = self.types_by_name.get(&name).to_vec();
                homes.retain(|&di| defs[di].file != at);
            }
            for di in homes {
                see(&mut names, name.clone(), di);
            }
        }
        names
    }

    /// Adds to `reach`, per definition, the units of the files of this model that could
    /// reference it across the file boundary: every file opening a type's namespace, every
    /// other part of a member's type, and every file the corpus-wide fallback led to it,
    /// as `visible` records. Counting by namespace keeps the cost linear in the corpus.
    pub(crate) fn add_reach(
        &self,
        files: &[FileDigest],
        defs: &[CorpusDef],
        visible: &[Visible],
        reach: &mut [usize],
    ) {
        let mut by_namespace: HashMap<String, usize> = HashMap::new();
        let mut by_part: HashMap<Part, usize> = HashMap::new();
        for (f, seen) in files.iter().zip(visible) {
            let units = f.index().units().len();
            if units == 0 || !links_by_namespace(f) {
                continue;
            }
            let open = self.opened(f);
            let parts = parts_of(f);
            let distinct: BTreeSet<usize> = seen.values().flatten().copied().collect();
            for di in distinct {
                let ruled = match &self.homes[&di] {
                    Home::Type(namespace) => open.contains(namespace),
                    Home::Member(part) => parts.contains(part),
                };
                if !ruled {
                    reach[di] += units;
                }
            }
            for namespace in open {
                *by_namespace.entry(namespace).or_default() += units;
            }
            for part in parts {
                *by_part.entry(part).or_default() += units;
            }
        }
        for (&di, home) in &self.homes {
            let reaching = match home {
                Home::Type(namespace) => by_namespace.get(namespace),
                Home::Member(part) => by_part.get(part),
            };
            // The definition's own file opens its namespace and holds its part.
            let own = files[defs[di].file].index().units().len();
            reach[di] += reaching.copied().unwrap_or(0) - own;
        }
    }

    /// The namespaces `f` opens: the global namespace, each it declares and those enclosing
    /// it, each a `using` names, and each a `global using` anywhere names.
    fn opened(&self, f: &FileDigest) -> BTreeSet<String> {
        let captures = f.linkage();
        let mut open = BTreeSet::from([String::new()]);
        for namespace in captures.declared_namespaces() {
            let mut prefix = String::new();
            for part in namespace.split('.') {
                if !prefix.is_empty() {
                    prefix.push('.');
                }
                prefix.push_str(part);
                open.insert(prefix.clone());
            }
        }
        open.extend(
            captures
                .imports()
                .iter()
                .map(|s| namespace_name(&s.module_name)),
        );
        open.extend(self.global_usings.iter().cloned());
        open
    }
}

/// The type parts `f` declares, each once.
fn parts_of(f: &FileDigest) -> BTreeSet<Part> {
    let captures = f.linkage();
    let regions = captures.regions();
    regions
        .iter()
        .map(|r| {
            (
                captures.namespace_at(&r.span),
                module_path_of(regions, &r.span),
            )
        })
        .collect()
}

/// Definitions by name.
#[derive(Default)]
struct ByName(HashMap<String, Vec<usize>>);

impl ByName {
    fn add(&mut self, d: &CorpusDef, di: usize) {
        self.0.entry(d.name.clone()).or_default().push(di);
    }

    fn get(&self, name: &str) -> &[usize] {
        self.0.get(name).map_or(&[], Vec::as_slice)
    }
}

/// A namespace name as written, `A . B`, without the whitespace: `A.B`.
fn namespace_name(written: &str) -> String {
    written.split_whitespace().collect()
}
