//! Path ignoring. Vendored and generated source should not be measured at all: it is not
//! the author's code, and a large vendored tree skews the percentile baseline every scanned
//! file feeds. Ignore patterns drop matching files at collection time, before parsing, so
//! they leave both the findings and the baseline. Patterns follow gitignore rules, matched
//! against the path relative to the scanned root.

use globset::{GlobBuilder, GlobMatcher};

/// A pattern `globset` cannot compile. The glob error is part of the message, so it is not
/// also chained as a source.
#[derive(Debug, thiserror::Error)]
#[error("ignore pattern `{pattern}`: {error}")]
pub struct IgnoreError {
    pattern: String,
    error: globset::Error,
}

#[derive(Clone, Debug)]
struct IgnorePattern {
    negated: bool,
    dir_only: bool,
    glob: GlobMatcher,
}

/// Compiled gitignore-style patterns. A leading `!` negates (re-includes), a trailing `/`
/// matches directories only, and blank patterns are dropped. A leading `/`, or any `/`
/// before the final character, anchors a pattern to the root; otherwise it matches at any
/// depth. `*` and `?` stop at a separator, `**` spans them.
#[derive(Clone, Debug, Default)]
pub struct IgnoreSet(Vec<IgnorePattern>);

impl IgnoreSet {
    pub fn new<I>(patterns: I) -> Result<Self, IgnoreError>
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        let mut out = Vec::new();
        for raw in patterns {
            let raw = raw.as_ref();
            let (negated, pat) = match raw.strip_prefix('!') {
                Some(rest) => (true, rest),
                None => (false, raw),
            };
            let (dir_only, pat) = match pat.strip_suffix('/') {
                Some(rest) => (true, rest),
                None => (false, pat),
            };
            if pat.is_empty() {
                continue;
            }
            let glob = gitignore_glob(pat).map_err(|error| IgnoreError {
                pattern: raw.to_owned(),
                error,
            })?;
            out.push(IgnorePattern {
                negated,
                dir_only,
                glob,
            });
        }
        Ok(Self(out))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `path`, relative to the scanned root and `/`-separated, is ignored. The last
    /// matching pattern decides, so a later negation re-includes an earlier match.
    /// Directory-only patterns match only when `is_dir`.
    pub fn is_ignored(&self, path: &str, is_dir: bool) -> bool {
        let path = path.replace('\\', "/");
        let mut ignored = false;
        for p in &self.0 {
            if (!p.dir_only || is_dir) && p.glob.is_match(&path) {
                ignored = !p.negated;
            }
        }
        ignored
    }
}

/// One pattern anchored as gitignore anchors it: an unanchored pattern matches at any
/// depth, which is a leading `**/`.
pub(crate) fn gitignore_glob(pat: &str) -> Result<GlobMatcher, globset::Error> {
    if let Some(rest) = pat.strip_prefix('/') {
        separator_glob(rest)
    } else if pat.contains('/') {
        separator_glob(pat)
    } else {
        separator_glob(&format!("**/{pat}"))
    }
}

/// A glob whose `*` and `?` stop at a separator. Braces are literal, as gitignore reads
/// them, where `globset` would expand them as alternatives.
pub(crate) fn separator_glob(pat: &str) -> Result<GlobMatcher, globset::Error> {
    let pat = pat.replace('{', "\\{").replace('}', "\\}");
    GlobBuilder::new(&pat)
        .literal_separator(true)
        .backslash_escape(true)
        .build()
        .map(|g| g.compile_matcher())
}
