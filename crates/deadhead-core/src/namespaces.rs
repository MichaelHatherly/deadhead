//! The names a [`LinkageModel::Namespace`] language reaches across files: the top-level
//! declarations of the namespaces a file declares or opens, wherever their files sit.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::path::{Component, Path};

use crate::digest::FileDigest;
use crate::linkage::{
    CorpusDef, LinkageFlag, LinkageModel, Visibility, Visible, is_type_kind, linkage,
    module_path_of, see,
};
use crate::resolution::unbound_references;

/// The corpus definitions a [`LinkageModel::Namespace`] language reaches by namespace, each
/// keyed by name: each top-level type, and each other top-level declaration where
/// [`LinkageFlag::NamespaceSharesTopLevel`] shares it, by the namespace declaring it; each
/// top-level type corpus-wide; each type's members by that namespace and the type's module
/// path; and the namespaces a `global using` opens in every file.
#[derive(Default)]
pub(crate) struct NamespaceIndex {
    top_level: HashMap<String, ByName>,
    types_by_name: ByName,
    members: HashMap<Part, ByName>,
    homes: HashMap<usize, Home>,
    global_usings: BTreeSet<String>,
}

/// A type's part in one file: its namespace and its module path.
type Part = (String, Vec<String>);

/// Where a definition is reached from: a top-level declaration from its namespace, a member
/// from its type's parts.
enum Home {
    TopLevel(String),
    Member(Part),
}

/// Whether `f`'s language links by namespace.
pub(crate) fn links_by_namespace(f: &FileDigest) -> bool {
    linkage(f.language()).is_some_and(|l| l.model == LinkageModel::Namespace)
}

/// Whether `f`'s language has `flag`.
fn has_flag(f: &FileDigest, flag: LinkageFlag) -> bool {
    linkage(f.language()).is_some_and(|l| l.has(flag))
}

/// The namespace holding `span` of `f`: the module its path names where the language reads
/// one from the path, else the namespaces declared around it.
fn namespace_at(f: &FileDigest, span: &Range<usize>) -> String {
    match linkage(f.language()).and_then(|l| l.module_of_path) {
        Some(module) => module(f.path()),
        None => f.linkage().namespace_at(span),
    }
}

impl NamespaceIndex {
    pub(crate) fn new(files: &[FileDigest], defs: &[CorpusDef]) -> Self {
        let mut index = Self::default();
        for (di, d) in defs.iter().enumerate() {
            let file = &files[d.file];
            if !links_by_namespace(file) || d.visibility == Visibility::File {
                continue;
            }
            let namespace = namespace_at(file, &file.tree().byte_range(d.id));
            // A type's body is its own region, so its module path ends in its own name.
            let owners = match d.module_path.split_last() {
                Some((own, owners)) if is_type_kind(d.kind) && *own == d.name => owners,
                _ => &d.module_path[..],
            };
            if owners.is_empty() {
                let shared = has_flag(file, LinkageFlag::NamespaceSharesTopLevel);
                if is_type_kind(d.kind) {
                    index.types_by_name.add(d, di);
                }
                if shared || is_type_kind(d.kind) {
                    index
                        .top_level
                        .entry(namespace.clone())
                        .or_default()
                        .add(d, di);
                    index.homes.insert(di, Home::TopLevel(namespace));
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

    /// The cross-file names a file sees by namespace: the top-level declarations of each
    /// namespace it opens, only the public ones of a module it imports sealed. A file
    /// declaring a type sees the members of the same type in the same namespace elsewhere,
    /// the other parts of a partial class or a Swift extension's type.
    ///
    /// Under [`LinkageFlag::ProjectOpensNamespaces`] a name the file reads that none of
    /// those reach takes the same-named types anywhere.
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
        let sealed = sealed(&files[at]);
        let top_level: Vec<(&ByName, bool)> = open
            .iter()
            .filter_map(|namespace| {
                let by = self.top_level.get(namespace)?;
                Some((by, sealed.contains(namespace)))
            })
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
        let fallback = has_flag(&files[at], LinkageFlag::ProjectOpensNamespaces);
        let mut names = Visible::new();
        for name in wanted {
            let mut homes: Vec<usize> = top_level
                .iter()
                .flat_map(|&(by, sealed)| {
                    by.get(&name)
                        .iter()
                        .filter(move |&&di| !sealed || defs[di].visibility == Visibility::Public)
                })
                .chain(parts.iter().flat_map(|by| by.get(&name)))
                .copied()
                .filter(|&di| defs[di].file != at)
                .collect();
            if fallback && homes.is_empty() && read.contains(&name) {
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
    /// reference it across the file boundary: every file opening its namespace, sealed
    /// only where the definition is public, every other part of a member's type, and every
    /// file the corpus-wide fallback led to it, as `visible` records. Counting by namespace
    /// keeps the cost linear in the corpus.
    pub(crate) fn add_reach(
        &self,
        files: &[FileDigest],
        defs: &[CorpusDef],
        visible: &[Visible],
        reach: &mut [usize],
    ) {
        let mut by_namespace: HashMap<String, usize> = HashMap::new();
        let mut by_sealed_namespace: HashMap<String, usize> = HashMap::new();
        let mut by_part: HashMap<Part, usize> = HashMap::new();
        for (f, seen) in files.iter().zip(visible) {
            let units = f.index().units().len();
            if units == 0 || !links_by_namespace(f) {
                continue;
            }
            let open = self.opened(f);
            let sealed = sealed(f);
            let parts = parts_of(f);
            let distinct: BTreeSet<usize> = seen.values().flatten().copied().collect();
            for di in distinct {
                let ruled = match &self.homes[&di] {
                    Home::TopLevel(namespace) => open.contains(namespace),
                    Home::Member(part) => parts.contains(part),
                };
                if !ruled {
                    reach[di] += units;
                }
            }
            for namespace in open {
                let counts = if sealed.contains(&namespace) {
                    &mut by_sealed_namespace
                } else {
                    &mut by_namespace
                };
                *counts.entry(namespace).or_default() += units;
            }
            for part in parts {
                *by_part.entry(part).or_default() += units;
            }
        }
        for (&di, home) in &self.homes {
            let reaching = match home {
                Home::TopLevel(namespace) => {
                    let public = defs[di].visibility == Visibility::Public;
                    let sealed = by_sealed_namespace.get(namespace).filter(|_| public);
                    by_namespace.get(namespace).copied().unwrap_or(0) + sealed.copied().unwrap_or(0)
                }
                Home::Member(part) => by_part.get(part).copied().unwrap_or(0),
            };
            // The definition's own file opens its namespace and holds its part.
            let own = files[defs[di].file].index().units().len();
            reach[di] += reaching - own;
        }
    }

    /// The namespaces `f` opens: the global namespace where its language declares
    /// namespaces in source, else the module its path names, each it declares and those
    /// enclosing it, each a `using` or `import` names, and each a `global using` anywhere
    /// names.
    fn opened(&self, f: &FileDigest) -> BTreeSet<String> {
        let captures = f.linkage();
        let home = match linkage(f.language()).and_then(|l| l.module_of_path) {
            Some(module) => module(f.path()),
            None => String::new(),
        };
        let mut open = BTreeSet::from([home]);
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

/// The modules `f` imports sealed, reaching only their public declarations: where its
/// language reads a module from the path, each it imports without `@testable`, its own
/// aside.
fn sealed(f: &FileDigest) -> BTreeSet<String> {
    let Some(module) = linkage(f.language()).and_then(|l| l.module_of_path) else {
        return BTreeSet::new();
    };
    let imports = f.linkage().imports();
    let testable: BTreeSet<String> = imports
        .iter()
        .filter(|s| s.testable)
        .map(|s| namespace_name(&s.module_name))
        .collect();
    let own = module(f.path());
    imports
        .iter()
        .map(|s| namespace_name(&s.module_name))
        .filter(|m| *m != own && !testable.contains(m))
        .collect()
}

/// The type parts `f` declares, each once.
fn parts_of(f: &FileDigest) -> BTreeSet<Part> {
    let captures = f.linkage();
    let regions = captures.regions();
    regions
        .iter()
        .map(|r| (namespace_at(f, &r.span), module_path_of(regions, &r.span)))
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

/// A Swift package target's module: the directory under the last `Sources` or `Tests` in the
/// file's absolute path, so `Sources/App/Views/V.swift` is in `App` however the scan spells
/// it. Empty for a file outside that layout, as an Xcode project's are, so its files share
/// one module.
pub(crate) fn swiftpm_module(path: &Path) -> String {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let parts: Vec<&str> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect();
    parts
        .windows(3)
        .rfind(|w| w[0] == "Sources" || w[0] == "Tests")
        .map_or_else(String::new, |w| w[1].to_owned())
}

/// A namespace name as written, `A . B`, without the whitespace: `A.B`.
fn namespace_name(written: &str) -> String {
    written.split_whitespace().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swift_package_module_is_read_below_the_last_sources_directory() {
        let module = |p: &str| swiftpm_module(Path::new(p));
        assert_eq!(module("/home/Sources/proj/Sources/App/A.swift"), "App");
        assert_eq!(module("/proj/Tests/AppTests/Fixtures/F.swift"), "AppTests");
        assert_eq!(module("/proj/Example/E.swift"), "");
    }
}
