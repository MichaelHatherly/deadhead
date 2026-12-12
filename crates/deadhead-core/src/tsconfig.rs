//! The module aliases a TypeScript or JavaScript project declares: `compilerOptions.baseUrl`
//! and `compilerOptions.paths` in the nearest `tsconfig.json` or `jsconfig.json` above a
//! file, read through any relative `extends` chain. Paths are `/`-separated, in the space
//! the corpus paths are written in.

use std::collections::HashMap;
use std::fs;

use serde_json::Value;

use crate::linkage::{corpus_join, posix_dirname};

/// The file names a project config goes by, the first found in a directory winning.
const CONFIG_NAMES: [&str; 2] = ["tsconfig.json", "jsconfig.json"];

/// How many `extends` links a config chain follows, so a cycle cannot recurse forever.
const MAX_EXTENDS: usize = 16;

/// One project's alias settings, resolved against the configs that set them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Aliases {
    /// The directory a bare specifier resolves from.
    base_url: Option<String>,
    /// Each `paths` pattern and the directory-joined targets it maps to, in config order.
    paths: Vec<(String, Vec<String>)>,
}

/// The aliases bearing on each directory holding a corpus script file.
#[derive(Clone, Debug, Default)]
pub(crate) struct JsAliases {
    projects: Vec<Aliases>,
    by_dir: HashMap<String, usize>,
}

impl JsAliases {
    /// Reads the configs above each of `paths` that holds a script file. A directory is
    /// searched upward through the parents its path spells, so a relative corpus stops at
    /// its own top.
    pub(crate) fn load<'p>(paths: impl IntoIterator<Item = &'p str>) -> Self {
        let mut out = Self::default();
        let mut nearest: HashMap<String, Option<usize>> = HashMap::new();
        let mut loaded: HashMap<String, Option<usize>> = HashMap::new();
        for path in paths.into_iter().filter(|p| is_script(p)) {
            let dir = posix_dirname(path).to_owned();
            if let Some(i) = out.nearest(&dir, &mut nearest, &mut loaded) {
                out.by_dir.insert(dir, i);
            }
        }
        out
    }

    /// The project index governing `dir`, memoised for every directory the search passes.
    fn nearest(
        &mut self,
        dir: &str,
        nearest: &mut HashMap<String, Option<usize>>,
        loaded: &mut HashMap<String, Option<usize>>,
    ) -> Option<usize> {
        let mut passed = Vec::new();
        let mut at = dir.to_owned();
        let found = loop {
            if let Some(&known) = nearest.get(&at) {
                break known;
            }
            passed.push(at.clone());
            let config = CONFIG_NAMES
                .iter()
                .map(|name| corpus_join(&at, name))
                .find(|path| fs::metadata(path).is_ok_and(|m| m.is_file()));
            if let Some(config) = config {
                let index = *loaded.entry(config.clone()).or_insert_with(|| {
                    let aliases = read_chain(&config, 0)?;
                    let empty = aliases.base_url.is_none() && aliases.paths.is_empty();
                    (!empty).then(|| {
                        self.projects.push(aliases);
                        self.projects.len() - 1
                    })
                });
                break index;
            }
            let parent = posix_dirname(&at).to_owned();
            if parent == at || at.is_empty() {
                break None;
            }
            at = parent;
        };
        for dir in passed {
            nearest.insert(dir, found);
        }
        found
    }

    /// The paths `spec`, a bare specifier in the file at `from`, names under its project's
    /// aliases: each target of the best-matching `paths` pattern, else the specifier under
    /// `baseUrl`. An exact pattern beats a wildcard, and among wildcards the longest prefix
    /// wins, as TypeScript picks.
    pub(crate) fn targets(&self, from: &str, spec: &str) -> Vec<String> {
        let Some(&i) = self.by_dir.get(posix_dirname(from)) else {
            return Vec::new();
        };
        let project = &self.projects[i];
        let exact = project.paths.iter().find(|(pattern, _)| pattern == spec);
        let matched = exact.map(|(_, targets)| targets.clone()).or_else(|| {
            project
                .paths
                .iter()
                .filter_map(|(pattern, targets)| {
                    let (prefix, suffix) = pattern.split_once('*')?;
                    let star = spec.strip_prefix(prefix)?.strip_suffix(suffix)?;
                    Some((prefix.len(), targets, star))
                })
                .max_by_key(|&(len, _, _)| len)
                .map(|(_, targets, star)| {
                    targets.iter().map(|t| t.replacen('*', star, 1)).collect()
                })
        });
        match (matched, &project.base_url) {
            (Some(targets), _) => targets,
            (None, Some(base)) => vec![corpus_join(base, spec)],
            (None, None) => Vec::new(),
        }
    }
}

/// Whether `path` is a file the ECMAScript linkage reads.
fn is_script(path: &str) -> bool {
    [".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx", ".mts", ".cts"]
        .iter()
        .any(|ext| path.ends_with(ext))
}

/// The aliases of the config at `path`, a child's settings overriding the ones it extends.
/// `baseUrl` resolves against the config setting it, and each `paths` target against
/// `baseUrl` when one is in effect, else against the config setting `paths`.
fn read_chain(path: &str, depth: usize) -> Option<Aliases> {
    let text = fs::read_to_string(path).ok()?;
    let config: Value = serde_json::from_str(&strip_jsonc(&text)).ok()?;
    let dir = posix_dirname(path);
    let parent = (depth < MAX_EXTENDS)
        .then(|| extended(&config, dir))
        .flatten()
        .and_then(|p| read_chain(&p, depth + 1));
    let options = config.get("compilerOptions");
    let base_url = options
        .and_then(|o| o.get("baseUrl"))
        .and_then(Value::as_str)
        .map(|b| corpus_join(dir, b))
        .or_else(|| parent.as_ref().and_then(|p| p.base_url.clone()));
    let own_paths = options
        .and_then(|o| o.get("paths"))
        .and_then(Value::as_object);
    let paths = match own_paths {
        Some(map) => {
            let from = base_url.as_deref().unwrap_or(dir);
            map.iter()
                .map(|(pattern, targets)| {
                    let targets = targets
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(|t| corpus_join(from, t))
                        .collect();
                    (pattern.clone(), targets)
                })
                .collect()
        }
        None => parent.map_or_else(Vec::new, |p| p.paths),
    };
    Some(Aliases { base_url, paths })
}

/// The config `config` extends, when it names a relative file: a package name resolves
/// through `node_modules`, which the corpus does not hold.
fn extended(config: &Value, dir: &str) -> Option<String> {
    let target = match config.get("extends")? {
        Value::String(s) => s.as_str(),
        Value::Array(items) => items.last()?.as_str()?,
        _ => return None,
    };
    if !target.starts_with("./") && !target.starts_with("../") {
        return None;
    }
    let path = corpus_join(dir, target);
    let named_json = std::path::Path::new(&path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    Some(if named_json {
        path
    } else {
        format!("{path}.json")
    })
}

/// `text` with the comments and trailing commas a config may hold removed, so it parses as
/// JSON. Neither is touched inside a string.
fn strip_jsonc(text: &str) -> String {
    drop_trailing_commas(&drop_comments(text))
}

fn drop_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => copy_string(&mut chars, &mut out),
            '/' if chars.peek() == Some(&'/') => while chars.next_if(|&n| n != '\n').is_some() {},
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                skip_block_comment(&mut chars);
            }
            _ => out.push(c),
        }
    }
    out
}

/// Consumes a block comment's body from `chars`, through its closing `*/`.
fn skip_block_comment(chars: &mut impl Iterator<Item = char>) {
    let mut last = ' ';
    for n in chars {
        if last == '*' && n == '/' {
            break;
        }
        last = n;
    }
}

fn drop_trailing_commas(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => copy_string(&mut chars, &mut out),
            ',' => {
                let closes = chars.clone().find(|n| !n.is_whitespace());
                if !matches!(closes, Some('}' | ']')) {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// Copies a string literal whose opening quote was just read, escapes included, through
/// its closing quote.
fn copy_string(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, out: &mut String) {
    out.push('"');
    while let Some(s) = chars.next() {
        out.push(s);
        match s {
            '\\' => out.extend(chars.next()),
            '"' => break,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::strip_jsonc;

    #[test]
    fn strip_jsonc_drops_comments_and_trailing_commas_outside_strings() {
        let text =
            "{\n  // a\n  \"u\": \"http://x/*y*/\", /* b */\n  \"l\": [1, 2, // c\n  ],\n}\n";
        let value: serde_json::Value = serde_json::from_str(&strip_jsonc(text)).unwrap();
        assert_eq!(value["u"], "http://x/*y*/");
        assert_eq!(value["l"], serde_json::json!([1, 2]));
    }
}
