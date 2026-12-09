//! Compiled queries shared across a test process. Compiling a query costs far more than
//! indexing a small source, so each query text compiles once and every later call reuses it.

#![allow(dead_code, reason = "each test module uses a different part")]

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use deadhead_core::{CompiledLanguage, ConceptQuery, LanguageProfile, ScopesQuery};

/// Leaks one value per key, so the cache can hand out `&'static` references.
fn cached<T: Sync>(
    cache: &'static LazyLock<Mutex<HashMap<String, &'static T>>>,
    key: &str,
    make: impl FnOnce() -> T,
) -> &'static T {
    let mut map = cache.lock().unwrap();
    if let Some(&hit) = map.get(key) {
        return hit;
    }
    let value: &'static T = Box::leak(Box::new(make()));
    map.insert(key.to_owned(), value);
    value
}

static CONCEPTS: LazyLock<Mutex<HashMap<String, &'static ConceptQuery>>> =
    LazyLock::new(Mutex::default);
static SCOPES: LazyLock<Mutex<HashMap<String, &'static ScopesQuery>>> =
    LazyLock::new(Mutex::default);
static LANGUAGES: LazyLock<Mutex<HashMap<String, &'static CompiledLanguage>>> =
    LazyLock::new(Mutex::default);

/// The key of `query` compiled for `language`. A dialect shares its base language's scopes
/// query text, so the text alone would hand TSX the query compiled for TypeScript.
fn key(language: &tree_sitter::Language, query: &str) -> String {
    let name = language.name().unwrap_or_default();
    format!("{name}\0{}\0{query}", language.node_kind_count())
}

/// `query` compiled for `language`, keyed by both.
pub fn concept(language: &tree_sitter::Language, query: &str) -> &'static ConceptQuery {
    cached(&CONCEPTS, &key(language, query), || {
        ConceptQuery::new(language, query).unwrap()
    })
}

/// The scopes query `query` compiled for `language`, keyed by both.
pub fn scopes(language: &tree_sitter::Language, query: &str) -> &'static ScopesQuery {
    cached(&SCOPES, &key(language, query), || {
        ScopesQuery::new(language, query).unwrap()
    })
}

/// `profile` compiled once per name, dialect and queries.
pub fn compiled(profile: LanguageProfile) -> &'static CompiledLanguage {
    let key = format!(
        "{}\0{}\0{}\0{}\0{}",
        profile.name,
        profile.dialect.as_deref().unwrap_or(""),
        profile.query,
        profile.scopes.as_deref().unwrap_or(""),
        profile.imports.as_deref().unwrap_or("")
    );
    cached(&LANGUAGES, &key, || CompiledLanguage::new(profile).unwrap())
}
