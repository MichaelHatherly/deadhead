//! The `linguist-generated` and `linguist-vendored` attributes as git reads them from the
//! `.gitattributes` files a walk passes through.

use std::fs;
use std::path::{Path, PathBuf};

use globset::GlobMatcher;

use crate::ignore::gitignore_glob;

/// A linguist attribute that marks a file as code nobody in the repository writes by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Linguist {
    Generated,
    Vendored,
}

impl Linguist {
    /// Every attribute, in the order a file marked by more than one takes its reason.
    pub(crate) const ALL: [Self; 2] = [Self::Generated, Self::Vendored];

    fn name(self) -> &'static str {
        match self {
            Self::Generated => "linguist-generated",
            Self::Vendored => "linguist-vendored",
        }
    }

    /// Whether `token` sets this attribute (`Some(true)`), unsets it (`Some(false)`), or
    /// names another.
    fn read(self, token: &str) -> Option<bool> {
        let name = self.name();
        let negated = token.strip_prefix('-').or_else(|| token.strip_prefix('!'));
        match (token.strip_prefix(name), negated) {
            (Some("" | "=true"), _) => Some(true),
            (Some("=false"), _) => Some(false),
            (_, Some(rest)) if rest == name => Some(false),
            _ => None,
        }
    }
}

/// One `.gitattributes` file's lines setting or unsetting the attributes a walk reads, each
/// pattern relative to the directory holding the file, `base` relative to the walk's root.
pub(crate) struct LinguistAttributes {
    file: PathBuf,
    base: String,
    rules: Vec<(GlobMatcher, Linguist, bool)>,
}

impl LinguistAttributes {
    /// The lines of `file` that set or unset one of `wanted`, or `None` when it has none or
    /// cannot be read. As git reads attributes, a negated or quoted pattern, a macro
    /// definition and a pattern naming a directory match no file.
    pub(crate) fn read(file: &Path, base: String, wanted: &[Linguist]) -> Option<Self> {
        let text = fs::read_to_string(file).ok()?;
        let mut rules = Vec::new();
        for line in text.lines() {
            let mut tokens = line.split_whitespace();
            let Some(pattern) = tokens.next() else {
                continue;
            };
            let unmatchable = ['#', '!', '"', '['].iter().any(|&c| pattern.starts_with(c))
                || pattern.ends_with('/');
            let (false, Ok(glob)) = (unmatchable, gitignore_glob(pattern)) else {
                continue;
            };
            let tokens: Vec<&str> = tokens.collect();
            for &attribute in wanted {
                if let Some(set) = tokens.iter().filter_map(|t| attribute.read(t)).next_back() {
                    rules.push((glob.clone(), attribute, set));
                }
            }
        }
        (!rules.is_empty()).then(|| Self {
            file: file.to_owned(),
            base,
            rules,
        })
    }

    /// The last of this file's lines on `attribute` matching `rel`, a path relative to the
    /// walk's root.
    fn verdict(&self, rel: &str, attribute: Linguist) -> Option<bool> {
        let local = if self.base.is_empty() {
            rel
        } else {
            rel.strip_prefix(&self.base)?.strip_prefix('/')?
        };
        let mut matching = self
            .rules
            .iter()
            .filter(|(glob, a, _)| *a == attribute && glob.is_match(local));
        matching.next_back().map(|&(_, _, set)| set)
    }
}

/// The `.gitattributes` marking `rel` with `attribute`, from `stack` ordered root first. A
/// deeper file overrides a shallower one, and within one file the last matching line
/// decides.
pub(crate) fn marked_by_attributes<'a>(
    stack: &'a [LinguistAttributes],
    rel: &str,
    attribute: Linguist,
) -> Option<&'a Path> {
    let deepest = stack
        .iter()
        .rev()
        .find_map(|a| Some((a.verdict(rel, attribute)?, &a.file)));
    match deepest {
        Some((true, file)) => Some(file),
        _ => None,
    }
}
