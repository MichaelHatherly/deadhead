//! Elixir's lexically scoped directives: the aliases and imports a file declares, each with
//! the part of the file it holds over, as Elixir's compiler tracks them.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Range, RangeInclusive};

use crate::candidates::ScopedVisible;
use crate::digest::FileDigest;
use crate::linkage::{CorpusDef, module_path_of};
use crate::metrics::{parameter_count, signature_list};

/// How a directive writes its module: as written, its first component read through the
/// aliases in force, or as the full name.
pub(crate) enum Written {
    Expanded(String),
    Full(String),
}

/// What a directive binds: an alias, under its `as:` name or else the module's last
/// component, or an import's functions, those `only` lists where it lists them, less those
/// `except` lists by arity.
pub(crate) enum Binds<'f> {
    Alias(Option<&'f str>),
    Import {
        only: Option<&'f BTreeSet<String>>,
        except: &'f BTreeSet<String>,
    },
}

/// One directive: where it is written, the part of the file it holds over, the module it
/// names and what it binds.
pub(crate) struct Directive<'f> {
    pub start: usize,
    pub holds: Range<usize>,
    pub module: Written,
    pub binds: Binds<'f>,
}

impl Directive<'_> {
    /// The module the directive names, its first component read through the aliases of
    /// `scoped` in force where it is written.
    pub fn module(&self, scoped: &ScopedVisible) -> String {
        match &self.module {
            Written::Full(module) => module.clone(),
            Written::Expanded(written) => {
                let separator = scoped.separator;
                let (first, rest) = written.split_once(separator).unwrap_or((written, ""));
                match scoped.binding_at(first, self.start) {
                    Some(b) if rest.is_empty() => scoped.bindings[b].module.clone(),
                    Some(b) => format!("{}{separator}{rest}", scoped.bindings[b].module),
                    None => written.clone(),
                }
            }
        }
    }
}

/// The directives of `file` in source order. An `alias`, `import` or `require ..., as:`
/// holds from its end to the end of the scope holding it. Each module binds `__MODULE__` to
/// itself over its span, and one nested in `M` as `A.C` binds `A` to `M.A` from its start to
/// the end of the scope holding it, as the `require ..., as:` Elixir emits for it. Either
/// stops early at a later part of its call, `else` after `do`, which starts again from the
/// aliases in force before the call.
pub(crate) fn directives<'f>(file: &'f FileDigest, separator: &str) -> Vec<Directive<'f>> {
    let scopes = file.index().scope_captures();
    let clauses = file.linkage().clauses();
    let reach = |span: &Range<usize>, hoist: bool, from: usize| {
        let scope = scopes
            .owning_scope(span.clone(), hoist)
            .expect("the source scope holds every statement");
        let scope = scopes.scopes()[scope].byte_range();
        let end = clauses
            .iter()
            .filter(|c| {
                c.start >= span.end
                    && c.block.start <= span.start
                    && span.end <= c.block.end
                    && scope.start <= c.block.start
                    && c.block.end <= scope.end
            })
            .map(|c| c.start)
            .fold(scope.end, usize::min);
        from..end
    };
    let mut out = Vec::new();
    for statement in file.linkage().imports() {
        let holds = reach(&statement.span, false, statement.span.end);
        let as_name = statement
            .alias
            .as_deref()
            .filter(|&a| a != statement.module_name);
        for written in module_names(&statement.module_name) {
            out.push(Directive {
                start: statement.span.start,
                holds: holds.clone(),
                module: Written::Expanded(written),
                binds: match statement.alias {
                    Some(_) => Binds::Alias(as_name),
                    None => Binds::Import {
                        only: statement.listed.then_some(&statement.names),
                        except: &statement.hidden,
                    },
                },
            });
        }
    }
    let regions = file.linkage().regions();
    for region in regions {
        let path = module_path_of(regions, &region.span);
        out.push(Directive {
            start: region.span.start,
            holds: region.span.clone(),
            module: Written::Full(path.join(separator)),
            binds: Binds::Alias(Some("__MODULE__")),
        });
        let first = region.name.split(separator).next().unwrap_or_default();
        if path.len() > 1 && first != "Elixir" {
            let enclosing = path[..path.len() - 1].join(separator);
            out.push(Directive {
                start: region.span.start,
                holds: reach(&region.span, true, region.span.start),
                module: Written::Full(format!("{enclosing}{separator}{first}")),
                binds: Binds::Alias(Some(first)),
            });
        }
    }
    out.sort_by_key(|d| d.start);
    out
}

/// The modules an `alias` or `import` names, written `A.B`, or `A.{B, C}` for several under
/// one prefix.
fn module_names(written: &str) -> Vec<String> {
    let written: String = written.split_whitespace().collect();
    match written.split_once(".{") {
        Some((prefix, rest)) => rest
            .trim_end_matches('}')
            .split(',')
            .filter(|part| !part.is_empty())
            .map(|part| format!("{prefix}.{part}"))
            .collect(),
        None => vec![written],
    }
}

/// The last component of a module name, `B` for `A.B`.
pub(crate) fn last_name<'a>(module: &'a str, separator: &str) -> &'a str {
    module.rsplit(separator).next().unwrap_or(module).trim()
}

/// Whether an `only:` list, its keywords written `f:`, names `name`.
pub(crate) fn lists(only: &BTreeSet<String>, name: &str) -> bool {
    only.iter().any(|n| n.trim_end_matches(':') == name)
}

/// The arities an `except:` list drops, by name, each entry written `f: 1`. An entry whose
/// arity is no literal drops nothing.
pub(crate) fn excepted(except: &BTreeSet<String>) -> BTreeMap<&str, BTreeSet<usize>> {
    let mut out: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for entry in except {
        let Some((name, arity)) = entry.rsplit_once(':') else {
            continue;
        };
        if let Ok(arity) = arity.trim().parse() {
            out.entry(name.trim().trim_matches('"'))
                .or_default()
                .insert(arity);
        }
    }
    out
}

/// The arities `def` answers to: its parameter count, less any the defaults of a same-named
/// clause of its module with that count let a call leave out, as a bodiless head
/// `def f(a, b \\ 1)` does for the clauses after it. `None` when no unit holds its signature.
pub(crate) fn arities(
    def: &CorpusDef,
    defs: &[CorpusDef],
    siblings: &[usize],
    files: &[FileDigest],
) -> Option<RangeInclusive<usize>> {
    let signature = |d: &CorpusDef| {
        let view = files[d.file].view();
        let unit = &view.units()[d.unit?];
        let list = signature_list(&view, unit)?;
        let defaults = view.flat.text(list, view.source).matches("\\\\").count();
        Some((parameter_count(&view, unit), defaults))
    };
    let (count, _) = signature(def)?;
    let defaults = siblings
        .iter()
        .map(|&di| &defs[di])
        .filter(|d| d.name == def.name)
        .filter_map(signature)
        .filter(|&(c, _)| c == count)
        .map(|(_, defaults)| defaults)
        .max()
        .unwrap_or(0);
    Some(count.saturating_sub(defaults)..=count)
}
