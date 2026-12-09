//! Factoring a repeated pattern out of a rule query. Tree-sitter queries have no include
//! or macro form, so a fragment is a named piece of query text defined in a comment and
//! spliced where `@name` references it:
//!
//! ```text
//! ; fragment: signature = [(call_expression) (typed_expression (call_expression))]
//! (function_definition (signature @signature)) @needs_docstring
//! ```
//!
//! Load-time validation is why rules are queries, and an error at an offset into text the
//! author never wrote would defeat it. So expansion keeps every line where it was and
//! records each spliced span, letting a query error inside one name the fragment, where it
//! was defined and where it was used.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::config::ConfigError;
use crate::patterns::PatternSpec;

/// A definition line: `; fragment: <name> = <query text>`, to end of line.
static FRAGMENT_DEF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*;[ \t]*fragment:[ \t]*([A-Za-z_]\w*)[ \t]*=[ \t]*(.*)$")
        .expect("the fragment definition pattern compiles")
});

/// A reference to a fragment or a capture; which one depends on whether the name is a
/// defined fragment, so the two share a sigil and the table tells them apart.
static FRAGMENT_REF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"@([A-Za-z_]\w*)").expect("the fragment reference pattern compiles")
});

/// One named piece of query text and the 1-based line its definition sits on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fragment {
    pub name: String,
    pub text: String,
    pub line: usize,
}

/// Query text with every fragment reference expanded, and the map back to where each
/// spliced byte came from: `spans` pairs a byte range of `text` with its fragment, in
/// ascending order. `text` keeps the line structure of its source, so an offset outside
/// every span sits on the line it sat on before expansion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpandedQuery {
    text: String,
    spans: Vec<(Range<usize>, Fragment)>,
    used_at: BTreeMap<String, usize>,
}

impl ExpandedQuery {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn spans(&self) -> &[(Range<usize>, Fragment)] {
        &self.spans
    }

    /// Where byte `offset` of the expanded text came from, phrased for a rule author:
    /// inside a splice, the fragment with the lines it was defined and first used on;
    /// otherwise the line of `path`.
    pub fn error_site(&self, offset: usize, path: &Path) -> String {
        let path = path.display();
        if let Some((_, frag)) = self.spans.iter().find(|(r, _)| r.contains(&offset)) {
            let at = self.used_at.get(&frag.name).copied().unwrap_or(0);
            return format!(
                "fragment `{}` (defined at line {}, used at line {at}) of {path}",
                frag.name, frag.line
            );
        }
        format!("line {} of {path}", line_at_offset(&self.text, offset))
    }
}

/// The 1-based line holding byte `offset` of `text`.
pub(crate) fn line_at_offset(text: &str, offset: usize) -> usize {
    let end = offset.min(text.len());
    text.as_bytes()[..end].split(|&b| b == b'\n').count()
}

/// Every `; fragment:` definition in `source`, by name. A name defined twice is an error:
/// taking the last would make the file's meaning depend on its order.
pub fn collect_fragments(
    source: &str,
    path: &Path,
) -> Result<BTreeMap<String, Fragment>, ConfigError> {
    let mut out: BTreeMap<String, Fragment> = BTreeMap::new();
    for caps in FRAGMENT_DEF.captures_iter(source) {
        let whole = caps.get(0).expect("group 0 always participates");
        let name = caps[1].to_owned();
        let line = line_at_offset(source, whole.start());
        if let Some(earlier) = out.get(&name) {
            return Err(ConfigError::new(format!(
                "fragment `{name}` at line {line} of {} is already defined at line {}",
                path.display(),
                earlier.line
            )));
        }
        let text = caps[2].trim().to_owned();
        out.insert(name.clone(), Fragment { name, text, line });
    }
    Ok(out)
}

/// `source` with every fragment reference replaced by its definition. Expansion is one
/// level: a reference inside a fragment's own text is left alone.
pub fn expand_fragments(source: &str, path: &Path) -> Result<ExpandedQuery, ConfigError> {
    let fragments = collect_fragments(source, path)?;
    let unchanged = || ExpandedQuery {
        text: source.to_owned(),
        spans: Vec::new(),
        used_at: BTreeMap::new(),
    };
    if fragments.is_empty() {
        return Ok(unchanged());
    }
    let stripped = FRAGMENT_DEF.replace_all(source, "");
    let mut text = String::with_capacity(stripped.len());
    let mut spans = Vec::new();
    let mut used_at = BTreeMap::new();
    let mut last = 0;
    for caps in FRAGMENT_REF.captures_iter(&stripped) {
        let Some(frag) = fragments.get(&caps[1]) else {
            continue;
        };
        let whole = caps.get(0).expect("group 0 always participates");
        text.push_str(&stripped[last..whole.start()]);
        let from = text.len();
        text.push_str(&frag.text);
        spans.push((from..text.len(), frag.clone()));
        used_at
            .entry(frag.name.clone())
            .or_insert_with(|| line_at_offset(&stripped, whole.start()));
        last = whole.end();
    }
    text.push_str(&stripped[last..]);
    Ok(ExpandedQuery {
        text,
        spans,
        used_at,
    })
}

/// Rejects a fragment whose name is also a declared rule: `@name` cannot mean both a rule
/// to report and a shape to splice.
pub(crate) fn check_fragment_names(
    fragments: &BTreeMap<String, Fragment>,
    specs: &[PatternSpec],
    path: &Path,
) -> Result<(), ConfigError> {
    match fragments
        .values()
        .find(|f| specs.iter().any(|s| s.name == f.name))
    {
        Some(frag) => Err(ConfigError::new(format!(
            "fragment `{}` at line {} of {} has the same name as a declared rule. Rename one: \
             a capture cannot be both a rule and a fragment",
            frag.name,
            frag.line,
            path.display()
        ))),
        None => Ok(()),
    }
}
