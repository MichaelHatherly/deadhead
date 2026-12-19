//! C++ name lookup by namespace. A namespace hides no name from another translation unit,
//! but a reference names a namespace's member only through the namespace: qualified by it,
//! bare from inside it, or where a `using` or a namespace alias opens it. [`CppLookup`]
//! reads, for one reference, the namespaces its lookup searches and in what order, so a
//! namespace narrows the definitions a name reaches and never widens them.
//!
//! Name-based, as the rest of the linkage: a qualifier is matched against the namespaces the
//! candidate definitions sit in, never resolved on its own. A class member is reached
//! through an object or its class, which this lookup does not follow, so member access
//! reaches no namespace member.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::bindings::{Definition, Namespace, name_text};
use crate::digest::FileDigest;
use crate::flat_tree::{FlatTree, NodeId};
use crate::linkage::{
    LinkageFlag, ModuleRegion, is_type_kind, linkage, module_path_of, top_level_definitions,
};
use crate::resolution::reaches;
use crate::units::FileView;

/// A namespace's path, outermost first: `[A, B]` for `A::B`.
pub(crate) type Path = Vec<String>;

/// The namespaces the regions containing `range` name, outermost first, `namespace A::B`
/// read as `A` then `B`, and `namespace A::inline B` as `A`.
pub(crate) fn namespace_path(regions: &[ModuleRegion], range: &Range<usize>) -> Path {
    module_path_of(regions, range)
        .iter()
        .flat_map(|name| split_path(name))
        .filter(|part| inline_name(part).is_none())
        .collect()
}

fn split_path(written: &str) -> impl Iterator<Item = String> + '_ {
    written
        .split("::")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
}

/// The name in the part `inline B` of a nested namespace's name.
fn inline_name(part: &str) -> Option<&str> {
    part.strip_prefix("inline")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map(str::trim_start)
}

/// `path` with each namespace of `inline` dropped, since its members are those of the
/// namespace around it.
pub(crate) fn through_inline(path: Path, inline: &BTreeSet<Path>) -> Path {
    let mut out = Path::new();
    for part in path {
        out.push(part);
        if inline.contains(&out) {
            out.pop();
        }
    }
    out
}

/// The namespace path of the definition named by `node`: the namespaces around it, then
/// those its declarator's qualifier names, `[Catch]` for `int Catch::helper(int)`.
pub(crate) fn definition_path(
    flat: &FlatTree,
    source: &str,
    regions: &[ModuleRegion],
    node: NodeId,
) -> Path {
    let around = namespace_path(regions, &flat.byte_range(node));
    match qualifier(flat, source, node) {
        Qualifier::Scoped { global, scopes } => qualified(around, global, scopes),
        Qualifier::Bare | Qualifier::Dependent => around,
    }
}

/// Whether an out-of-line definition at `path` is a namespace's member, given the
/// `namespaces` known to exist: the global namespace always is, and any other path a class.
pub(crate) fn namespace_member(path: &[String], namespaces: &BTreeSet<Path>) -> bool {
    path.is_empty() || namespaces.contains(path)
}

/// `scopes` read from the namespace `around`, or from the global one when `global`.
fn qualified(mut around: Path, global: bool, scopes: Path) -> Path {
    if global {
        return scopes;
    }
    around.extend(scopes);
    around
}

/// How a name is qualified.
enum Qualifier {
    Bare,
    /// `A::B::f`, or `::A::f` when `global`: the scopes before the name, outermost first.
    Scoped {
        global: bool,
        scopes: Path,
    },
    /// A scope no name spells, `T::f` behind a template parameter or `decltype(x)::f`.
    Dependent,
}

/// The qualifier written before the name `node`, through a template's arguments, `f<int>`,
/// and a destructor's tilde, `~Foo`. A `::` the parse inserted to recover, as between a
/// macro and a function's name, qualifies nothing.
fn qualifier(flat: &FlatTree, source: &str, node: NodeId) -> Qualifier {
    let mut name = node;
    while let Some(parent) = flat.parent(name) {
        let wraps = match flat.kind_name(parent) {
            "template_function" | "template_type" => flat.children(parent).next() == Some(name),
            "destructor_name" => true,
            _ => false,
        };
        if !wraps {
            break;
        }
        name = parent;
    }
    let mut scopes = Vec::new();
    let mut global = false;
    let mut at = name;
    while let Some(parent) = flat.parent(at).filter(|&p| {
        flat.kind_name(p) == "qualified_identifier" && flat.children(p).last() == Some(at)
    }) {
        let inserted = flat
            .children(parent)
            .any(|c| flat.kind_name(c) == "::" && flat.byte_range(c).is_empty());
        let Some(scope) = flat.children(parent).next().filter(|_| !inserted) else {
            break;
        };
        match flat.kind_name(scope) {
            "::" => global = true,
            "namespace_identifier" => scopes.push(flat.text(scope, source).to_owned()),
            "template_type" => match flat.children(scope).next() {
                Some(class) => scopes.push(flat.text(class, source).to_owned()),
                None => return Qualifier::Dependent,
            },
            _ => return Qualifier::Dependent,
        }
        at = parent;
    }
    if at == name {
        return Qualifier::Bare;
    }
    scopes.reverse();
    Qualifier::Scoped { global, scopes }
}

/// The qualifier written in a macro body just before a name, `before` being the body's text
/// up to the name.
fn written_qualifier(before: &str) -> Option<Qualifier> {
    let mut rest = before.trim_end();
    if rest.ends_with('.') || rest.ends_with("->") {
        return None;
    }
    let mut scopes = Vec::new();
    let mut global = false;
    while let Some(head) = rest.strip_suffix("::") {
        let head = head.trim_end();
        let start = head
            .char_indices()
            .rev()
            .find(|&(_, c)| !(c.is_alphanumeric() || c == '_'))
            .map_or(0, |(i, c)| i + c.len_utf8());
        if start == head.len() {
            if head.ends_with('>') || head.ends_with(')') {
                return Some(Qualifier::Dependent);
            }
            global = true;
            break;
        }
        scopes.push(head[start..].to_owned());
        rest = &head[..start];
    }
    if scopes.is_empty() && !global {
        return Some(Qualifier::Bare);
    }
    scopes.reverse();
    Some(Qualifier::Scoped { global, scopes })
}

/// A namespace as a `using` or an alias writes it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Written {
    global: bool,
    path: Path,
}

impl Written {
    fn parse(text: &str) -> Self {
        Self {
            global: text.trim_start().starts_with("::"),
            path: split_path(text).collect(),
        }
    }

    /// The namespaces it may name from namespace `scope`, innermost reading first: each
    /// namespace around `scope` with the path appended, then the path from the global one.
    fn readings(&self, scope: &[String]) -> Vec<Path> {
        if self.global {
            return vec![self.path.clone()];
        }
        (0..=scope.len())
            .rev()
            .map(|k| scope[..k].iter().chain(&self.path).cloned().collect())
            .collect()
    }
}

/// What a `using` or a namespace alias declares.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum UsingKind {
    /// `using namespace A::B;`
    Directive(Written),
    /// `using A::f;`: the namespace and the name.
    Declaration(Written, String),
    /// `namespace fs = A::B;`: the alias and what it names.
    Alias(String, Written),
}

/// A `using` or a namespace alias: what it declares, the namespace path it is written in,
/// and the bytes of its file from its end to the end of the block holding it, or `None`
/// outside a block, where it holds for the rest of the file within its namespace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Using {
    kind: UsingKind,
    scope: Path,
    from: usize,
    block: Option<Range<usize>>,
}

/// What C++ lookup reads of one file beyond its namespace regions, gathered in one walk of
/// its tree: every `using` and namespace alias, the inline namespaces, each by its path, and
/// the functions declared at namespace scope, each by its namespace path and name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CppScopes {
    usings: Vec<Using>,
    inline: Vec<Path>,
    declared: Vec<(Path, String)>,
}

impl CppScopes {
    pub(crate) fn read(flat: &FlatTree, source: &str, regions: &[ModuleRegion]) -> Self {
        let mut out = Self::default();
        let count = u32::try_from(flat.node_count()).expect("a tree's node ids fit a u32");
        for n in (0..count).map(NodeId::new) {
            match flat.kind_name(n) {
                "using_declaration" | "namespace_alias_definition" => {
                    out.usings.extend(using(flat, source, regions, n));
                }
                "namespace_definition" => {
                    out.inline
                        .extend(inline_namespaces(flat, source, regions, n));
                }
                "declaration" if at_namespace_scope(flat, n) => {
                    let name = function_declarator(flat, n).and_then(|d| function_name(flat, d));
                    out.declared.extend(name.map(|name| {
                        let path = definition_path(flat, source, regions, name);
                        (path, flat.text(name, source).to_owned())
                    }));
                }
                _ => {}
            }
        }
        out
    }
}

/// The inline namespaces the `namespace_definition` `n` opens, `inline namespace B` or the
/// `B` of `namespace A::inline B`, each by its path.
fn inline_namespaces(
    flat: &FlatTree,
    source: &str,
    regions: &[ModuleRegion],
    n: NodeId,
) -> Vec<Path> {
    let Some(name) = flat.named_children(n).find(|&c| {
        matches!(
            flat.kind_name(c),
            "namespace_identifier" | "nested_namespace_specifier"
        )
    }) else {
        return Vec::new();
    };
    let whole = flat.text(n, source).starts_with("inline");
    let mut around = flat
        .ancestors(n)
        .find(|&a| flat.kind_name(a) == "namespace_definition")
        .map_or_else(Path::new, |a| {
            let body = flat.children(a).last().unwrap_or(a);
            namespace_path(regions, &flat.byte_range(body))
        });
    let mut out = Vec::new();
    for part in split_path(flat.text(name, source)) {
        let named = inline_name(&part);
        let inline = whole || named.is_some();
        around.push(named.unwrap_or(&part).to_owned());
        if inline {
            out.push(around.clone());
            around.pop();
        }
    }
    out
}

/// The `using`s or the namespace alias `n` declares, each held from its end to the end of the
/// block holding it, else for the rest of its file. One in a class names a base's members and
/// is left out.
fn using(flat: &FlatTree, source: &str, regions: &[ModuleRegion], n: NodeId) -> Vec<Using> {
    let Some(holder) = flat.ancestors(n).find(|&a| {
        matches!(
            flat.kind_name(a),
            "translation_unit" | "compound_statement" | "field_declaration_list"
        )
    }) else {
        return Vec::new();
    };
    let end = flat.byte_range(n).end;
    let block = match flat.kind_name(holder) {
        "field_declaration_list" => return Vec::new(),
        "compound_statement" => Some(end..flat.byte_range(holder).end),
        _ => None,
    };
    let scope = lookup_scope(flat, source, regions, n);
    using_kinds(flat, source, n)
        .into_iter()
        .map(|kind| Using {
            kind,
            scope: scope.clone(),
            from: end,
            block: block.clone(),
        })
        .collect()
}

/// What the `using` or namespace alias `n` declares, one per name of `using A::f, B::g;`.
fn using_kinds(flat: &FlatTree, source: &str, n: NodeId) -> Vec<UsingKind> {
    if flat.kind_name(n) == "namespace_alias_definition" {
        let mut named = flat.named_children(n).map(|c| flat.text(c, source));
        return match (named.next(), named.next()) {
            (Some(alias), Some(target)) => {
                vec![UsingKind::Alias(alias.to_owned(), Written::parse(target))]
            }
            _ => Vec::new(),
        };
    }
    if flat.children(n).any(|c| flat.kind_name(c) == "namespace") {
        return flat
            .named_children(n)
            .last()
            .map(|target| UsingKind::Directive(Written::parse(flat.text(target, source))))
            .into_iter()
            .collect();
    }
    let text = flat.text(n, source);
    text.strip_prefix("using")
        .unwrap_or(text)
        .trim_end_matches(';')
        .split(',')
        .filter_map(|target| {
            let (namespace, name) = target.rsplit_once("::")?;
            let written = if namespace.trim().is_empty() {
                Written {
                    global: true,
                    path: Path::new(),
                }
            } else {
                Written::parse(namespace)
            };
            Some(UsingKind::Declaration(written, name.trim().to_owned()))
        })
        .collect()
}

/// The namespace path a name at `n` is looked up from: the namespaces around it or, past
/// the name of an out-of-line definition holding it, `int Catch::f() { ... }` or
/// `struct Catch::Foo { ... }`, those around the definition and those its qualifier names.
fn lookup_scope(flat: &FlatTree, source: &str, regions: &[ModuleRegion], n: NodeId) -> Path {
    let around = |m: NodeId| namespace_path(regions, &flat.byte_range(m));
    let start = flat.byte_range(n).start;
    let outermost = flat
        .ancestors(n)
        .filter_map(|a| {
            let name = defined_name(flat, a).filter(|&m| flat.byte_range(m).start < start)?;
            match qualifier(flat, source, name) {
                Qualifier::Scoped { global, scopes } => Some((a, global, scopes)),
                Qualifier::Bare | Qualifier::Dependent => None,
            }
        })
        .last();
    match outermost {
        Some((definition, global, scopes)) => qualified(around(definition), global, scopes),
        None => around(n),
    }
}

/// The name the function, class or variable definition `n` defines.
fn defined_name(flat: &FlatTree, n: NodeId) -> Option<NodeId> {
    match flat.kind_name(n) {
        "function_definition" => function_declarator(flat, n).and_then(|d| function_name(flat, d)),
        "struct_specifier" | "class_specifier" | "init_declarator" => flat
            .named_children(n)
            .find(|&c| flat.kind_name(c) == "qualified_identifier")
            .and_then(|c| innermost_name(flat, c)),
        _ => None,
    }
}

fn enclosing_function(flat: &FlatTree, n: NodeId) -> Option<NodeId> {
    flat.ancestors(n)
        .find(|&a| flat.kind_name(a) == "function_definition")
}

/// Whether the declaration `n` sits at namespace scope, in no function, class or parse
/// error.
fn at_namespace_scope(flat: &FlatTree, n: NodeId) -> bool {
    !flat.ancestors(n).any(|a| {
        matches!(
            flat.kind_name(a),
            "compound_statement" | "field_declaration_list" | "ERROR"
        )
    })
}

/// The function declarator of the definition or declaration `n`, through the pointer and
/// reference declarators of its return type.
fn function_declarator(flat: &FlatTree, n: NodeId) -> Option<NodeId> {
    let mut declarator = flat.children(n).find(|&c| {
        matches!(
            flat.kind_name(c),
            "function_declarator" | "pointer_declarator" | "reference_declarator"
        )
    })?;
    while flat.kind_name(declarator) != "function_declarator" {
        declarator = flat.named_children(declarator).find(|&c| {
            matches!(
                flat.kind_name(c),
                "function_declarator" | "pointer_declarator" | "reference_declarator"
            )
        })?;
    }
    Some(declarator)
}

/// The name a function declarator declares, through its qualifier and template arguments.
fn function_name(flat: &FlatTree, declarator: NodeId) -> Option<NodeId> {
    innermost_name(flat, flat.named_children(declarator).next()?)
}

fn innermost_name(flat: &FlatTree, mut name: NodeId) -> Option<NodeId> {
    loop {
        name = match flat.kind_name(name) {
            "qualified_identifier" => flat.children(name).last()?,
            "template_function" | "template_type" | "destructor_name" => {
                flat.named_children(name).next()?
            }
            _ => return Some(name),
        };
    }
}

/// What a C++ corpus tells lookup beyond any one file: the namespaces it declares, its
/// inline namespaces, and where each namespace-scope function is declared.
pub(crate) struct CppCorpus {
    pub namespaces: BTreeSet<Path>,
    pub inline: BTreeSet<Path>,
    declared_in: HashMap<(Path, String), Vec<usize>>,
}

impl CppCorpus {
    pub(crate) fn new(files: &[FileDigest]) -> Self {
        let inline = corpus_inline(files);
        let mut declared_in: HashMap<(Path, String), Vec<usize>> = HashMap::new();
        for (i, f) in files.iter().enumerate().filter(|(_, f)| looks_up(f)) {
            for (path, name) in &f.cpp_scopes().declared {
                let path = through_inline(path.clone(), &inline);
                declared_in.entry((path, name.clone())).or_default().push(i);
            }
        }
        Self {
            namespaces: corpus_namespaces(files, &inline),
            inline,
            declared_in,
        }
    }

    /// Whether one of `files` declares the function `name` in namespace `path`.
    pub(crate) fn declares(&self, path: &[String], name: &str, files: &BTreeSet<usize>) -> bool {
        self.declared_in
            .get(&(path.to_vec(), name.to_owned()))
            .is_some_and(|homes| homes.iter().any(|f| files.contains(f)))
    }
}

/// Whether `file`'s language reads names through [`CppLookup`].
pub(crate) fn looks_up(file: &FileDigest) -> bool {
    linkage(file.language()).is_some_and(|l| l.has(LinkageFlag::NamespaceLookup))
}

/// The inline namespaces the [`looks_up`] files of a corpus declare. One declared inline
/// stays so where it is opened again without the keyword.
pub(crate) fn corpus_inline(files: &[FileDigest]) -> BTreeSet<Path> {
    files
        .iter()
        .flat_map(|f| f.cpp_scopes().inline.iter().cloned())
        .collect()
}

/// Every namespace the [`looks_up`] files of a corpus declare, a nested one with each
/// namespace around it, read through those in `inline`.
pub(crate) fn corpus_namespaces(files: &[FileDigest], inline: &BTreeSet<Path>) -> BTreeSet<Path> {
    files
        .iter()
        .filter(|f| looks_up(f))
        .flat_map(|f| {
            let regions = f.linkage().regions();
            regions.iter().flat_map(move |r| {
                let path = through_inline(namespace_path(regions, &r.span), inline);
                (1..=path.len()).map(move |k| path[..k].to_vec())
            })
        })
        .collect()
}

/// The lookup one reference makes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Reading {
    /// A name the lookup cannot place, in a macro body expanded wherever it is used or
    /// inside a parse error: every candidate whose namespace path ends with the qualifier
    /// written before it stays, every candidate for a bare name.
    Unscoped(Path),
    /// A name no namespace holds, a class member or a namespace's own name: none stays.
    Nothing,
    /// A name in a parse error that may be a local the parse lost: none stays, though any
    /// candidate may be the one meant.
    Unread,
    /// The namespaces searched, in tiers: the first tier holding a candidate keeps every
    /// candidate it holds and hides the tiers after it. `argued` tells whether
    /// argument-dependent lookup runs when none holds one: it searches the namespaces of a
    /// call's argument types, which deadhead does not read.
    Search {
        tiers: Vec<Vec<Target>>,
        argued: bool,
    },
}

/// A namespace a definition must sit in to be found, and whether only a type is: the class a
/// qualifier names is in its own scope, `Bar::Bar`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Target {
    path: Path,
    types_only: bool,
}

impl Reading {
    /// Whether the reference reads a name some namespace may hold.
    pub(crate) fn places(&self) -> bool {
        !matches!(self, Self::Nothing)
    }

    /// Whether argument-dependent lookup runs when [`Self::ordinary`] finds nothing.
    pub(crate) fn argued(&self) -> bool {
        matches!(self, Self::Search { argued: true, .. })
    }

    /// Those of `candidates` ordinary lookup finds, `path` giving each one's namespace path
    /// and `is_type` whether it is a type.
    pub(crate) fn ordinary<'p, T: Copy>(
        &self,
        candidates: &[T],
        path: impl Fn(T) -> &'p [String],
        is_type: impl Fn(T) -> bool,
    ) -> Vec<T> {
        let those =
            |keep: &dyn Fn(T) -> bool| candidates.iter().copied().filter(|&c| keep(c)).collect();
        match self {
            Self::Unscoped(suffix) => those(&|c| path(c).ends_with(suffix)),
            Self::Nothing | Self::Unread => Vec::new(),
            Self::Search { tiers, .. } => tiers
                .iter()
                .map(|tier| -> Vec<T> {
                    those(&|c| {
                        tier.iter()
                            .any(|t| t.path == path(c) && (!t.types_only || is_type(c)))
                    })
                })
                .find(|found| !found.is_empty())
                .unwrap_or_default(),
        }
    }
}

/// What lookup in one file knows beyond it: the namespaces known to exist, the inline
/// namespaces, and the `using`s of the files it compiles with, which hold from its start.
pub(crate) struct Known<'k> {
    pub namespaces: &'k BTreeSet<Path>,
    pub inline: &'k BTreeSet<Path>,
    pub included: Vec<&'k Using>,
}

impl<'k> Known<'k> {
    /// The `using`s outside a block of `files`, read by a file compiling with them.
    pub(crate) fn included_from(
        all: &'k [FileDigest],
        files: impl IntoIterator<Item = usize>,
    ) -> Vec<&'k Using> {
        files
            .into_iter()
            .filter(|&f| looks_up(&all[f]))
            .flat_map(|f| all[f].cpp_scopes().usings.iter())
            .filter(|u| u.block.is_none())
            .collect()
    }
}

/// One C++ file read for lookup: its namespace regions, every `using` and namespace alias in
/// force in it, and the namespaces and inline namespaces known to exist.
pub(crate) struct CppLookup<'f> {
    flat: &'f FlatTree,
    source: &'f str,
    regions: &'f [ModuleRegion],
    namespaces: &'f BTreeSet<Path>,
    inline: &'f BTreeSet<Path>,
    own: Vec<Opened<'f>>,
    included: Included<'f>,
}

/// A `using` or alias read for lookup: the namespace it is written in, and what it opens,
/// with aliases followed and inline namespaces dropped. `using` is the one the file itself
/// writes, for the bytes it holds over.
struct Opened<'f> {
    using: &'f Using,
    scope: Path,
    paths: Vec<Path>,
}

impl Opened<'_> {
    /// Whether it holds at byte `at` of its own file, for a name looked up from `scope`.
    fn holds(&self, at: usize, scope: &[String]) -> bool {
        match &self.using.block {
            Some(block) => block.contains(&at),
            None => self.using.from <= at && scope.starts_with(&self.scope),
        }
    }

    /// For a directive, each namespace it opens with the one its names land in: the
    /// innermost holding both the directive and the namespace it opens.
    fn landings(&self) -> impl Iterator<Item = (&[String], &Path)> {
        let directive = matches!(self.using.kind, UsingKind::Directive(_));
        self.paths.iter().filter(move |_| directive).map(|path| {
            let common = self.scope.iter().zip(path).take_while(|(a, b)| a == b);
            (&self.scope[..common.count()], path)
        })
    }
}

/// The `using`s the files a file compiles with write outside a block, indexed by what a
/// search asks of them. Each holds over the whole file, in the namespace it is written in.
#[derive(Default)]
struct Included<'f> {
    /// By the namespace a directive's names land in, the one it is written in and the one it
    /// opens.
    landing: HashMap<Path, Vec<(Path, Path)>>,
    /// By the namespace a directive is written in, those it opens.
    directives: HashMap<Path, Vec<Path>>,
    /// By the name declared, the namespace each declaration is written in and those it may
    /// name.
    declarations: HashMap<&'f str, Vec<(Path, Vec<Path>)>>,
    /// The same, by the name of an alias.
    aliases: HashMap<&'f str, Vec<(Path, Vec<Path>)>>,
}

impl<'f> Included<'f> {
    fn new(opened: Vec<Opened<'f>>) -> Self {
        let mut out = Self::default();
        for o in opened {
            for (landing, path) in o.landings() {
                out.landing
                    .entry(landing.to_vec())
                    .or_default()
                    .push((o.scope.clone(), path.clone()));
            }
            let (named, name) = match &o.using.kind {
                UsingKind::Directive(_) => {
                    out.directives.entry(o.scope).or_default().extend(o.paths);
                    continue;
                }
                UsingKind::Declaration(_, name) => (&mut out.declarations, name),
                UsingKind::Alias(name, _) => (&mut out.aliases, name),
            };
            named.entry(name).or_default().push((o.scope, o.paths));
        }
        out
    }
}

/// How many aliases a name is followed through. A chain longer than any code writes is one
/// naming itself.
const ALIAS_DEPTH: usize = 8;

/// The namespaces `written` may name from `scope`, following an alias its first part names.
fn followed(
    written: &Written,
    scope: &[String],
    aliases: &HashMap<&str, Vec<(&Written, &Path)>>,
    depth: usize,
) -> Vec<Path> {
    let alias = written
        .path
        .first()
        .filter(|_| !written.global && depth > 0)
        .and_then(|first| aliases.get(first.as_str()))
        .and_then(|named| named.iter().rev().find(|(_, from)| scope.starts_with(from)));
    let Some((target, from)) = alias else {
        return written.readings(scope);
    };
    followed(target, from, aliases, depth - 1)
        .into_iter()
        .map(|p| {
            p.into_iter()
                .chain(written.path[1..].iter().cloned())
                .collect()
        })
        .collect()
}

impl<'f> CppLookup<'f> {
    pub(crate) fn new(
        flat: &'f FlatTree,
        source: &'f str,
        regions: &'f [ModuleRegion],
        scopes: &'f CppScopes,
        known: Known<'f>,
    ) -> Self {
        let Known {
            namespaces,
            inline,
            included,
        } = known;
        let mut seen = HashSet::new();
        let included: Vec<&Using> = included
            .into_iter()
            .filter(|u| seen.insert((&u.kind, &u.scope)))
            .collect();
        let mut aliases: HashMap<&str, Vec<(&Written, &Path)>> = HashMap::new();
        for u in included.iter().copied().chain(&scopes.usings) {
            if let UsingKind::Alias(name, target) = &u.kind {
                aliases.entry(name).or_default().push((target, &u.scope));
            }
        }
        let open = |u: &'f Using| {
            let (UsingKind::Directive(written)
            | UsingKind::Declaration(written, _)
            | UsingKind::Alias(_, written)) = &u.kind;
            Opened {
                using: u,
                scope: through_inline(u.scope.clone(), inline),
                paths: followed(written, &u.scope, &aliases, ALIAS_DEPTH)
                    .into_iter()
                    .map(|p| through_inline(p, inline))
                    .collect(),
            }
        };
        Self {
            flat,
            source,
            regions,
            namespaces,
            inline,
            own: scopes.usings.iter().map(open).collect(),
            included: Included::new(included.into_iter().map(open).collect()),
        }
    }

    /// The scopes written before the reference at node `n`, starting at byte `at`,
    /// outermost first: none for a bare or dependent name.
    pub(crate) fn written_scopes(&self, n: NodeId, at: usize) -> Path {
        let (flat, source) = (self.flat, self.source);
        let written = if flat.kind_name(n) == "preproc_arg" {
            written_qualifier(&source[flat.byte_range(n).start..at])
        } else {
            Some(qualifier(flat, source, n))
        };
        match written {
            Some(Qualifier::Scoped { scopes, .. }) => scopes,
            _ => Vec::new(),
        }
    }

    /// The lookup a reference to `name` at node `n`, starting at byte `at`, makes.
    pub(crate) fn reading(&self, n: NodeId, at: usize, name: &str) -> Reading {
        match self.read(n, at, name) {
            Reading::Unscoped(suffix) => Reading::Unscoped(through_inline(suffix, self.inline)),
            reading => reading,
        }
    }

    fn read(&self, n: NodeId, at: usize, name: &str) -> Reading {
        let (flat, source) = (self.flat, self.source);
        match flat.kind_name(n) {
            "field_identifier" => return Reading::Nothing,
            "preproc_arg" => {
                return match written_qualifier(&source[flat.byte_range(n).start..at]) {
                    Some(qualifier) => self.unplaced(n, at, name, qualifier),
                    None => Reading::Nothing,
                };
            }
            _ => {}
        }
        let qualifier = qualifier(flat, source, n);
        if flat.ancestors(n).any(|a| flat.kind_name(a) == "ERROR") {
            return match qualifier {
                Qualifier::Bare if !callee_or_type(flat, n) => Reading::Unread,
                _ => self.unplaced(n, at, name, qualifier),
            };
        }
        let names_namespace = flat.ancestors(n).any(|a| {
            flat.kind_name(a) == "namespace_alias_definition"
                || (flat.kind_name(a) == "using_declaration"
                    && flat.children(a).any(|c| flat.kind_name(c) == "namespace"))
        });
        if names_namespace {
            return Reading::Nothing;
        }
        self.search(n, at, name, qualifier)
    }

    /// The lookup of a name with no reliable place, in a macro body or a parse error: a
    /// candidate stays when its namespace path ends with the scopes `qualifier` writes, and
    /// a name qualified from the global namespace is searched as anywhere.
    fn unplaced(&self, n: NodeId, at: usize, name: &str, qualifier: Qualifier) -> Reading {
        match qualifier {
            Qualifier::Bare => Reading::Unscoped(Vec::new()),
            Qualifier::Scoped {
                global: false,
                scopes,
            } => Reading::Unscoped(scopes),
            Qualifier::Scoped { global: true, .. } | Qualifier::Dependent => {
                self.search(n, at, name, qualifier)
            }
        }
    }

    /// The tiers a name `qualifier` qualifies searches.
    fn search(&self, n: NodeId, at: usize, name: &str, qualifier: Qualifier) -> Reading {
        let scope = lookup_scope(self.flat, self.source, self.regions, n);
        let scope = through_inline(scope, self.inline);
        let force = InForce {
            lookup: self,
            at,
            scope: &scope,
        };
        let tiers = match qualifier {
            Qualifier::Dependent => return Reading::Nothing,
            Qualifier::Bare => {
                return Reading::Search {
                    tiers: force.bare_tiers(name).into_iter().map(targets).collect(),
                    argued: called_with_arguments(self.flat, n) && !self.in_member(n),
                };
            }
            Qualifier::Scoped {
                global: true,
                scopes,
            } => force.scoped_tiers(&[], &scopes, name),
            Qualifier::Scoped {
                global: false,
                scopes,
            } => force.scoped_tiers(&scope, &scopes, name),
        };
        Reading::Search {
            tiers: with_class(tiers, name),
            argued: false,
        }
    }

    /// Whether `n` sits in a member function, defined in its class or out of line, whose
    /// class's members a bare name may name.
    fn in_member(&self, n: NodeId) -> bool {
        let flat = self.flat;
        let Some(function) = enclosing_function(flat, n) else {
            return false;
        };
        let in_class = flat
            .ancestors(function)
            .find(|&a| flat.kind_name(a) != "template_declaration")
            .is_some_and(|a| flat.kind_name(a) == "field_declaration_list");
        in_class
            || function_declarator(flat, function)
                .and_then(|d| function_name(flat, d))
                .is_some_and(|name| {
                    let path = definition_path(flat, self.source, self.regions, name);
                    matches!(qualifier(flat, self.source, name), Qualifier::Scoped { .. })
                        && !namespace_member(&through_inline(path, self.inline), self.namespaces)
                })
    }
}

/// The `using`s in force for a reference at byte `at` of a file, looked up from `scope`.
struct InForce<'l> {
    lookup: &'l CppLookup<'l>,
    at: usize,
    scope: &'l [String],
}

impl InForce<'_> {
    /// The file's own `using`s holding where the reference sits.
    fn held(&self) -> impl DoubleEndedIterator<Item = &Opened<'_>> {
        let own = self.lookup.own.iter();
        own.filter(|o| o.holds(self.at, self.scope))
    }

    /// The file's own `using`s outside a block written before the reference, whose names a
    /// namespace it searches may hold.
    fn seen(&self) -> impl Iterator<Item = &Opened<'_>> {
        let own = self.lookup.own.iter();
        own.filter(|o| o.using.block.is_none() && o.using.from <= self.at)
    }

    /// The tiers a bare `name` searches: a `using` declaring it in a block, then each
    /// namespace from the reference's outward, with the names a `using` declares in it and
    /// those a directive opens there.
    fn bare_tiers(&self, name: &str) -> Vec<Vec<Path>> {
        let declares =
            |o: &&Opened| matches!(&o.using.kind, UsingKind::Declaration(_, n) if n == name);
        let in_block = self
            .held()
            .filter(|o| o.using.block.is_some())
            .filter(declares)
            .flat_map(|o| o.paths.iter().cloned())
            .collect();
        let mut tiers = vec![in_block];
        for k in (0..=self.scope.len()).rev() {
            let base = &self.scope[..k];
            let mut tier = vec![base.to_vec()];
            tier.extend(self.declared(base, name));
            tier.extend(self.nominated(self.opened(base)));
            tiers.push(tier);
        }
        tiers
    }

    /// The tiers `scopes::name` searches from namespace `from`: through the alias its first
    /// scope names where one holds, else from each namespace from `from` outward the
    /// namespace `scopes` names there and those a directive opens there, then those the
    /// directives of those namespaces open. A namespace holds the names a `using` declares
    /// in it too.
    fn scoped_tiers(&self, from: &[String], scopes: &[String], name: &str) -> Vec<Vec<Path>> {
        let through = |path: Path| through_inline(path, self.lookup.inline);
        let append = |base: &[String], rest: &[String]| through([base, rest].concat());
        let holding = |tier: Vec<Path>| {
            let declared: Vec<Path> = tier.iter().flat_map(|p| self.declared(p, name)).collect();
            [tier, declared].concat()
        };
        if let Some(targets) = scopes.first().and_then(|first| self.alias(first)) {
            return targets
                .iter()
                .map(|p| holding(vec![append(p, &scopes[1..])]))
                .collect();
        }
        let mut tiers = Vec::new();
        for k in (0..=from.len()).rev() {
            let base = &from[..k];
            let mut named = vec![append(base, scopes)];
            named.extend(self.opened(base).iter().map(|p| append(p, scopes)));
            let own: HashSet<&Path> = named.iter().collect();
            let opened = self.nominated(named.clone());
            let opened = opened.into_iter().filter(|p| !own.contains(p)).collect();
            tiers.push(holding(named));
            tiers.push(holding(opened));
        }
        tiers
    }

    /// What the alias `name` names here: the file's own latest, else the included one
    /// written in the innermost namespace.
    fn alias(&self, name: &str) -> Option<&[Path]> {
        let own = self
            .held()
            .rev()
            .find(|o| matches!(&o.using.kind, UsingKind::Alias(n, _) if n == name));
        if let Some(own) = own {
            return Some(&own.paths);
        }
        let included = self.lookup.included.aliases.get(name)?.iter();
        included
            .filter(|(scope, _)| self.scope.starts_with(scope))
            .max_by_key(|(scope, _)| scope.len())
            .map(|(_, paths)| paths.as_slice())
    }

    /// The namespaces a `using` outside a block, written in namespace `base`, takes `name`
    /// from.
    fn declared(&self, base: &[String], name: &str) -> Vec<Path> {
        let included = self.lookup.included.declarations.get(name);
        let included = included.into_iter().flatten();
        self.seen()
            .filter(|o| matches!(&o.using.kind, UsingKind::Declaration(_, n) if n == name))
            .map(|o| (&o.scope, &o.paths))
            .chain(included.map(|(scope, paths)| (scope, paths)))
            .filter(|(scope, _)| **scope == *base)
            .flat_map(|(_, paths)| paths.iter().cloned())
            .collect()
    }

    /// The namespaces the directives in force open into namespace `base`.
    fn opened(&self, base: &[String]) -> Vec<Path> {
        let included = self.lookup.included.landing.get(base);
        let included = included.into_iter().flatten();
        self.held()
            .flat_map(Opened::landings)
            .filter(|(landing, _)| *landing == base)
            .map(|(_, path)| path)
            .chain(
                included
                    .filter(|(scope, _)| self.scope.starts_with(scope))
                    .map(|(_, path)| path),
            )
            .cloned()
            .collect()
    }

    /// `paths` with every namespace a directive written in one of them opens, and so on
    /// through the namespaces those open.
    fn nominated(&self, paths: Vec<Path>) -> Vec<Path> {
        let mut known: HashSet<Path> = HashSet::new();
        let mut out: Vec<Path> = paths;
        out.retain(|p| known.insert(p.clone()));
        let mut i = 0;
        while i < out.len() {
            let included = self.lookup.included.directives.get(&out[i]);
            let opened: Vec<Path> = self
                .seen()
                .filter(|o| matches!(o.using.kind, UsingKind::Directive(_)) && o.scope == out[i])
                .flat_map(|o| &o.paths)
                .chain(included.into_iter().flatten())
                .filter(|p| !known.contains(*p))
                .cloned()
                .collect();
            for path in opened {
                if known.insert(path.clone()) {
                    out.push(path);
                }
            }
            i += 1;
        }
        out
    }
}

/// Whether the name `n` is a callee, `f(x)` or `f<T>(x)`, or a type.
fn callee_or_type(flat: &FlatTree, n: NodeId) -> bool {
    flat.kind_name(n) == "type_identifier"
        || flat.parent(n).is_some_and(|p| {
            matches!(flat.kind_name(p), "call_expression" | "template_function")
                && flat.children(p).next() == Some(n)
        })
}

/// Whether the name `n` is called with at least one argument, `f(x)` or `f<T>(x)`.
fn called_with_arguments(flat: &FlatTree, n: NodeId) -> bool {
    let callee = match flat.parent(n) {
        Some(p) if flat.kind_name(p) == "template_function" => p,
        _ => n,
    };
    let Some(call) = flat
        .parent(callee)
        .filter(|&c| flat.kind_name(c) == "call_expression")
    else {
        return false;
    };
    let mut children = flat.named_children(call);
    children.next() == Some(callee)
        && children.any(|args| {
            flat.kind_name(args) == "argument_list" && flat.named_children(args).next().is_some()
        })
}

/// Whether the `namespace_definition` `ns` names no namespace.
pub(crate) fn is_anonymous(flat: &FlatTree, ns: NodeId) -> bool {
    !flat.named_children(ns).any(|c| {
        matches!(
            flat.kind_name(c),
            "namespace_identifier" | "nested_namespace_specifier"
        )
    })
}

fn targets(paths: Vec<Path>) -> Vec<Target> {
    paths
        .into_iter()
        .map(|path| Target {
            path,
            types_only: false,
        })
        .collect()
}

/// `tiers` with, where `name` repeats the last scope, `Bar::Bar`, the class that scope names
/// in each tier, as the class's own name in its scope finds it.
fn with_class(tiers: Vec<Vec<Path>>, name: &str) -> Vec<Vec<Target>> {
    tiers
        .into_iter()
        .map(|tier| {
            let mut out = Vec::new();
            for path in tier {
                if path.last().is_some_and(|last| last == name) {
                    out.push(Target {
                        path: path[..path.len() - 1].to_vec(),
                        types_only: true,
                    });
                }
                out.push(Target {
                    path,
                    types_only: false,
                });
            }
            out
        })
        .collect()
}

/// A namespace-scope definition of the file, read for in-file lookup.
struct Member<'s> {
    node: NodeId,
    name: &'s str,
    namespace: Namespace,
    is_type: bool,
    path: Path,
}

/// The in-file binding C++ lookup gives each reference the scope walk leaves unbound or may
/// bind wrongly, `None` to unbind it. Lookup finds a file's own namespace-scope definitions
/// where the scope walk cannot, since a namespace's scope ends with its braces: a name in
/// another part of a namespace than its definition, `N::f` from outside `N`, or a member of
/// an anonymous or inline namespace. A qualified name is looked up again wherever the walk
/// bound it, as the walk reads `std::size` as the file's own `size`, or as the method or
/// field `size` around it. One qualified by a class of the file keeps its binding.
/// Argument-dependent lookup waits for the corpus, whose declared names come before it.
pub(crate) fn cpp_bindings(
    view: &FileView<'_>,
    regions: &[ModuleRegion],
    scopes: &CppScopes,
) -> Vec<(NodeId, Option<NodeId>)> {
    let (flat, source) = (view.flat, view.source);
    let caps = view.index.scope_captures();
    let inline: BTreeSet<Path> = scopes.inline.iter().cloned().collect();
    let members: Vec<Member> = top_level_definitions(caps, flat, regions)
        .into_iter()
        .map(|d| Member {
            node: d.node(),
            name: name_text(flat, d.node(), source),
            namespace: match d.namespace() {
                Namespace::Members => Namespace::Values,
                namespace => namespace,
            },
            is_type: is_type_kind(d.kind()),
            path: through_inline(definition_path(flat, source, regions, d.node()), &inline),
        })
        .collect();
    let classes: HashSet<&str> = caps
        .definitions()
        .iter()
        .filter(|d| is_type_kind(d.kind()))
        .map(|d| name_text(flat, d.node(), source))
        .collect();
    let namespace_scope: HashSet<NodeId> = members.iter().map(|m| m.node).collect();
    let in_class: HashSet<NodeId> = caps
        .definitions()
        .iter()
        .filter(|d| !d.kind().is_local() && !namespace_scope.contains(&d.node()))
        .map(Definition::node)
        .collect();
    let namespaces = BTreeSet::new();
    let known = Known {
        namespaces: &namespaces,
        inline: &inline,
        included: Vec::new(),
    };
    let lookup = CppLookup::new(flat, source, regions, scopes, known);
    caps.references()
        .iter()
        .filter(|r| !caps.is_definition(r.node()) && view.index.import(r.node()).is_none())
        .filter_map(|r| {
            let bound = view.index.binding(r.node());
            if let Some(d) = bound {
                let Qualifier::Scoped { scopes, .. } = qualifier(flat, source, r.node()) else {
                    return None;
                };
                let by_class = scopes.last().is_some_and(|s| classes.contains(s.as_str()));
                if by_class && in_class.contains(&d) {
                    return None;
                }
            }
            let name = r.name(source);
            let candidates: Vec<&Member> = members
                .iter()
                .filter(|m| m.name == name && reaches(r.namespace(), m.namespace))
                .collect();
            if candidates.is_empty() {
                return bound.map(|_| (r.node(), None));
            }
            let target = lookup
                .reading(r.node(), r.byte_range().start, name)
                .ordinary(&candidates, |m| &m.path, |m| m.is_type)
                .first()
                .map(|m| m.node);
            (target != bound).then_some((r.node(), target))
        })
        .collect()
}
