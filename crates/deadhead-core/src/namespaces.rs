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
    members: HashMap<(String, Vec<String>), ByName>,
    global_usings: BTreeSet<String>,
}

impl NamespaceIndex {
    pub(crate) fn new(files: &[FileDigest], defs: &[CorpusDef]) -> Self {
        let by_namespace = |f: &FileDigest| {
            linkage(f.language()).is_some_and(|l| l.model == LinkageModel::Namespace)
        };
        let mut index = Self::default();
        for (di, d) in defs.iter().enumerate() {
            let file = &files[d.file];
            if !by_namespace(file) {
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
                    index.types.entry(namespace).or_default().add(d, di);
                    index.types_by_name.add(d, di);
                }
            } else {
                let key = (namespace, owners.to_vec());
                index.members.entry(key).or_default().add(d, di);
            }
        }
        index.global_usings = files
            .iter()
            .filter(|f| by_namespace(f))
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
    /// names it reads.
    pub(crate) fn visible(
        &self,
        files: &[FileDigest],
        defs: &[CorpusDef],
        own: &[usize],
        at: usize,
    ) -> Visible {
        let captures = files[at].linkage();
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
        let regions = captures.regions();
        let types: Vec<&ByName> = open
            .iter()
            .filter_map(|namespace| self.types.get(namespace))
            .collect();
        let parts: Vec<&ByName> = regions
            .iter()
            .filter_map(|r| {
                let key = (
                    captures.namespace_at(&r.span),
                    module_path_of(regions, &r.span),
                );
                self.members.get(&key)
            })
            .collect();
        let read = unbound_references(&files[at]).into_iter().map(|r| r.name);
        let declared = own.iter().map(|&di| defs[di].name.clone());
        let wanted: BTreeSet<String> = read.chain(declared).collect();
        let mut names = Visible::new();
        for name in wanted {
            let mut homes: Vec<usize> = types
                .iter()
                .chain(&parts)
                .flat_map(|by| by.get(&name))
                .copied()
                .collect();
            if homes.is_empty() {
                homes = self.types_by_name.get(&name).to_vec();
            }
            for di in homes {
                if defs[di].file != at {
                    see(&mut names, name.clone(), di);
                }
            }
        }
        names
    }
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
