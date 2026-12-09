//! The `deadhead.tree` module read against the Rust flat tree it mirrors.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use deadhead_core::{
    CompiledLanguage, ConceptName, FileDigest, FileView, GrammarSource, LanguageProfile, NodeId,
    digest_file, path_extension,
};
use deadhead_grammars::Registry;
use deadhead_lua::{LAYOUT_VERSION, LuaError, Script, call};
use rayon::prelude::*;

const WALK: &str = r#"
local tree = require("deadhead.tree")
local M = { layout = 3 }

-- Walks by child and sibling links, so the visit order checks that ids are pre-order.
function M.walk(t, concepts)
  local rows, leaves, expected = {}, {}, 0
  local function visit(n)
    assert(n == expected, "pre-order id")
    expected = expected + 1
    local sb, eb = t:range(n)
    local sr, sc = t:start_point(n)
    local er, ec = t:end_point(n)
    local tags = {}
    for i, c in ipairs(concepts) do
      if t:is(n, c) then tags[#tags + 1] = c end
    end
    rows[#rows + 1] = table.concat({
      n, t:kind(n), t:kind_id(n), tostring(t:named(n)), tostring(t:parent(n)),
      tostring(t:first_child(n)), tostring(t:next_sibling(n)), t:subtree_end(n),
      sb, eb, sr, sc, er, ec, tostring(t:is_function(n)), tostring(t:binding(n)),
      table.concat(tags, ","),
    }, " ")
    local first = t:first_child(n)
    if first == nil then leaves[#leaves + 1] = t:text(n) end
    for c in t:children(n) do visit(c) end
  end
  visit(t:root())
  local count = 0
  for _ in t:descendants(t:root()) do count = count + 1 end
  assert(count == t:count(), "descendants covers the tree")
  return table.concat(rows, "\n"), table.concat(leaves)
end

function M.concepts(t, concepts)
  local out = {}
  for _, c in ipairs(concepts) do
    local ids = {}
    for n in t:nodes(c) do ids[#ids + 1] = n end
    out[#out + 1] = c .. ":" .. table.concat(ids, ",")
  end
  return table.concat(out, "\n")
end

function M.units(t)
  local out = {}
  for i = 0, t:unit_count() - 1 do
    local ids = {}
    for n in t:unit_nodes(i) do ids[#ids + 1] = n end
    out[#out + 1] = table.concat(ids, ",")
  end
  return table.concat(out, "\n")
end

function M.scopes(t)
  local out, names = {}, {}
  for i = 0, t:definition_count() - 1 do
    local d, kind, name = t:definition(i)
    local from, to = t:range(d)
    names[#names + 1] = name
    out[#out + 1] = table.concat({ "def", d, kind, tostring(t:is_definition(d)), tostring(t:innermost_scope(from, to)) }, " ")
  end
  for i = 0, t:reference_count() - 1 do
    local n, from, to = t:reference(i)
    out[#out + 1] = table.concat({ "ref", n, from, to, t:slice(from, to) }, " ")
  end
  for i = 0, t:scope_count() - 1 do
    local from, to = t:scope_range(i)
    local row = { "scope", from, to, tostring(t:scope_parent(i)) }
    for _, name in ipairs(names) do row[#row + 1] = tostring(t:scope_definition(i, name)) end
    out[#out + 1] = table.concat(row, " ")
  end
  return table.concat(out, "\n")
end

-- Every name the scopes query reads, by id: definitions, references, then parameter names,
-- each with its name's text and the name its node carries. Checks along the way that the
-- byte readers and the reverse lookup agree with the text.
function M.names(t)
  local out = { "count " .. t:name_count() }
  for i = 0, t:definition_count() - 1 do
    local d, _, id = t:definition(i)
    out[#out + 1] = table.concat({ "def", id, t:name(id), tostring(t:node_name(d)) }, "|")
  end
  for i = 0, t:reference_count() - 1 do
    local n, _, _, id = t:reference(i)
    out[#out + 1] = table.concat({ "ref", id, t:name(id), tostring(t:node_name(n)) }, "|")
  end
  for i = 0, t:tagged_count("parameter_name") - 1 do
    local p = t:tagged("parameter_name", i)
    local id = t:node_name(p)
    out[#out + 1] = table.concat({ "param", tostring(id), id and t:name(id) or "" }, "|")
  end
  for id = 0, t:name_count() - 1 do
    local s = t:name(id)
    assert(t:name_len(id) == #s, "name_len")
    for k = 0, #s - 1 do
      assert(t:name_byte(id, k) == s:byte(k + 1), "name_byte")
    end
    assert(t:name_id(s) == id, "name_id round trip")
  end
  assert(t:name_id("\0 not a name") == nil, "name_id of an absent name")
  return table.concat(out, "\n")
end

function M.named_children(t, n)
  local ids = {}
  for c in t:named_children(n) do ids[#ids + 1] = c end
  return table.concat(ids, ",")
end

return M
"#;

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../deadhead-grammars/tests/fixtures/corpus")
}

/// Every fixture of every bundled language, digested with no rules. A dialect shares its
/// language's directory and reads only the files carrying one of its extensions.
fn fixtures() -> Vec<FileDigest> {
    Registry::new()
        .profiles()
        .flat_map(|profile| profile_fixtures(profile, usize::MAX))
        .collect()
}

/// The first `limit` of `profile`'s fixtures, sorted by path, digested with no rules.
fn profile_fixtures(profile: &LanguageProfile, limit: usize) -> Vec<FileDigest> {
    let Ok(entries) = std::fs::read_dir(corpus_dir().join(&*profile.name)) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = entries
        .map(|e| e.unwrap().path())
        .filter(|path| {
            path_extension(path).is_some_and(|ext| profile.extensions.contains(&ext.into()))
        })
        .collect();
    paths.sort();
    paths.truncate(limit);
    let compiled = CompiledLanguage::new(profile.clone()).unwrap();
    paths
        .iter()
        .map(|path| {
            let bytes = std::fs::read(path).unwrap();
            digest_file(&compiled, &[], &[], path, &bytes, 0).unwrap()
        })
        .collect()
}

fn concept_names() -> Vec<&'static str> {
    ConceptName::ALL.iter().map(|c| c.capture()).collect()
}

fn opt(n: Option<NodeId>) -> String {
    n.map_or_else(|| "nil".to_owned(), |n| n.get().to_string())
}

/// The rows and leaf text [`WALK`] builds, from the Rust side.
fn rust_walk(view: &FileView<'_>) -> (String, String) {
    let flat = view.flat;
    let mut rows = Vec::new();
    let mut leaves = String::new();
    for n in flat.descendants(flat.root()) {
        let range = flat.byte_range(n);
        let start = flat.start_point(n);
        let end = flat.end_point(n);
        let tags: Vec<&str> = ConceptName::ALL
            .iter()
            .filter(|&&c| view.index[c].contains(n))
            .map(|c| c.capture())
            .collect();
        let end_of_subtree = flat.descendants(n).last().unwrap().get() + 1;
        rows.push(format!(
            "{} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            n.get(),
            flat.kind_name(n),
            flat.kind(n),
            flat.is_named(n),
            opt(flat.parent(n)),
            opt(flat.first_child(n)),
            opt(flat.next_sibling(n)),
            end_of_subtree,
            range.start,
            range.end,
            start.row,
            start.column,
            end.row,
            end.column,
            view.index.is_function(n),
            opt(view.index.binding(n)),
            tags.join(","),
        ));
        if flat.first_child(n).is_none() {
            leaves.push_str(flat.text(n, view.source));
        }
    }
    (rows.join("\n"), leaves)
}

fn rust_concepts(view: &FileView<'_>) -> String {
    ConceptName::ALL
        .iter()
        .map(|&c| {
            let ids: Vec<String> = view.index[c]
                .nodes()
                .iter()
                .map(|n| n.get().to_string())
                .collect();
            format!("{}:{}", c.capture(), ids.join(","))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn rust_units(view: &FileView<'_>) -> String {
    view.units()
        .iter()
        .map(|u| {
            u.nodes()
                .iter()
                .map(|n| n.get().to_string())
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The rows [`WALK`]'s `scopes` builds: definitions, references, then each scope with its
/// lookup of every defined name.
fn rust_scopes(view: &FileView<'_>) -> String {
    let caps = view.index.scope_captures();
    let text = |n: NodeId| view.flat.text(n, view.source).trim();
    let mut rows = Vec::new();
    for d in caps.definitions() {
        let n = d.node();
        let owner = caps.owning_scope(view.flat.byte_range(n), false);
        rows.push(format!(
            "def {} {} true {}",
            n.get(),
            d.kind().suffix(),
            owner.map_or_else(|| "nil".to_owned(), |s| s.to_string()),
        ));
    }
    for r in caps.references() {
        let range = r.byte_range();
        rows.push(format!(
            "ref {} {} {} {}",
            r.node().get(),
            range.start,
            range.end,
            &view.source[range.clone()],
        ));
    }
    for scope in caps.scopes() {
        let range = scope.byte_range();
        let mut row = format!(
            "scope {} {} {}",
            range.start,
            range.end,
            scope
                .parent()
                .map_or_else(|| "nil".to_owned(), |p| p.to_string()),
        );
        for d in caps.definitions() {
            row.push(' ');
            row.push_str(&opt(scope.definition(text(d.node()))));
        }
        rows.push(row);
    }
    rows.join("\n")
}

/// The rows [`WALK`]'s `names` builds. Ids are numbered by first occurrence: definitions in
/// capture order, references in capture order, then parameter names in pre-order. A node
/// carries a name when it is a definition, a reference naming the whole node, or a
/// parameter name.
fn rust_names(view: &FileView<'_>) -> String {
    let caps = view.index.scope_captures();
    let text = |n: NodeId| view.flat.text(n, view.source).trim();
    let params = view.index[ConceptName::ParameterName].nodes();
    let mut ids: HashMap<&str, usize> = HashMap::new();
    let mut intern = |name| {
        let next = ids.len();
        *ids.entry(name).or_insert(next)
    };
    let defs: Vec<_> = caps
        .definitions()
        .iter()
        .map(|d| (d.node(), intern(text(d.node()))))
        .collect();
    let refs: Vec<_> = caps
        .references()
        .iter()
        .map(|r| (r, intern(r.name(view.source))))
        .collect();
    let params: Vec<_> = params.iter().map(|&p| (p, intern(text(p)))).collect();
    let mut node_name: HashMap<NodeId, usize> = HashMap::new();
    node_name.extend(defs.iter().copied());
    node_name.extend(
        refs.iter()
            .filter(|(r, _)| r.byte_range() == view.flat.byte_range(r.node()))
            .map(|(r, id)| (r.node(), *id)),
    );
    node_name.extend(params.iter().copied());
    let by_id: HashMap<usize, &str> = ids.iter().map(|(&name, &id)| (id, name)).collect();
    let node = |n: NodeId| {
        node_name
            .get(&n)
            .map_or_else(|| "nil".to_owned(), ToString::to_string)
    };
    let mut rows = vec![format!("count {}", ids.len())];
    for &(n, id) in &defs {
        rows.push(format!("def|{id}|{}|{}", by_id[&id], node(n)));
    }
    for &(r, id) in &refs {
        rows.push(format!("ref|{id}|{}|{}", by_id[&id], node(r.node())));
    }
    for &(_, id) in &params {
        rows.push(format!("param|{id}|{}", by_id[&id]));
    }
    rows.join("\n")
}

fn walk_script() -> Script {
    Script::new("walk.lua", WALK)
}

fn assert_walks_agree(digest: &FileDigest, script: &Script) {
    let view = digest.view();
    let path = digest.path().display();
    let (rows, leaves): (String, String) = call(script, "walk", &view, concept_names()).unwrap();
    let (want_rows, want_leaves) = rust_walk(&view);
    assert_eq!(rows, want_rows, "{path}");
    assert_eq!(leaves, want_leaves, "{path}");
    let concepts: String = call(script, "concepts", &view, concept_names()).unwrap();
    assert_eq!(concepts, rust_concepts(&view), "{path}");
    let units: String = call(script, "units", &view, ()).unwrap();
    assert_eq!(units, rust_units(&view), "{path}");
    let scopes: String = call(script, "scopes", &view, ()).unwrap();
    assert_eq!(scopes, rust_scopes(&view), "{path}");
    let names: String = call(script, "names", &view, ()).unwrap();
    assert_eq!(names, rust_names(&view), "{path}");
}

#[test]
fn a_lua_walk_agrees_with_the_rust_walk_on_every_fixture() {
    let digests = fixtures();
    let languages: BTreeSet<&str> = digests.iter().map(FileDigest::language).collect();
    assert!(languages.len() >= 10, "{languages:?}");
    assert!(digests.iter().any(|d| !d.index().bindings().is_empty()));
    assert!(
        digests
            .iter()
            .any(|d| !d.index().scope_captures().scopes().is_empty())
    );
    let script = walk_script();
    for digest in &digests {
        assert_walks_agree(digest, &script);
    }
}

#[test]
fn every_fixture_parses_with_the_grammar_its_extension_names() {
    let registry = Registry::new();
    let digests = fixtures();
    assert!(
        digests
            .iter()
            .any(|d| d.path().extension() == Some("tsx".as_ref()))
    );
    for digest in &digests {
        let profile = registry.for_path(digest.path()).unwrap();
        assert!(
            digest.tree().language() == &profile.language,
            "{}",
            digest.path().display()
        );
    }
}

// Tree-sitter numbers the error node it inserts 0xFFFF, outside every grammar's kind table.
#[test]
fn an_error_node_reads_as_rust_names_it() {
    let registry = Registry::new();
    let profile = registry.language("typescript").unwrap();
    let compiled = CompiledLanguage::new(profile.clone()).unwrap();
    let bytes = b"const view = <div>{items.map(i => <Row key={i} />)}</div>;\n";
    let digest = digest_file(&compiled, &[], &[], Path::new("broken.ts"), bytes, 0).unwrap();
    let flat = digest.tree();
    assert!(
        flat.descendants(flat.root())
            .any(|n| flat.kind(n) == u16::MAX),
        "the fixture parses to an error node"
    );
    assert_walks_agree(&digest, &walk_script());
}

#[test]
fn named_children_skip_anonymous_nodes() {
    let digests = fixtures();
    let script = walk_script();
    for digest in digests.iter().take(5) {
        let view = digest.view();
        let flat = view.flat;
        for n in flat.descendants(flat.root()).take(200) {
            let got: String = call(&script, "named_children", &view, n.get()).unwrap();
            let want: Vec<String> = flat
                .named_children(n)
                .map(|c| c.get().to_string())
                .collect();
            assert_eq!(got, want.join(","));
        }
    }
}

const KEEPER: &str = r#"
local M = { layout = 3 }
local kept
function M.keep(t) kept = t; return t:count() end
function M.read_kept(t) return kept:kind(0) end
function M.iterate_kept(t) for _ in kept:descendants(0) do end end
function M.fail(t) kept = t; error("boom") end
return M
"#;

/// The first of [`fixtures`], digested alone.
fn one_digest() -> FileDigest {
    let registry = Registry::new();
    registry
        .profiles()
        .find_map(|profile| profile_fixtures(profile, 1).pop())
        .unwrap()
}

fn message(err: &LuaError) -> String {
    err.to_string()
}

#[test]
fn a_tree_kept_past_its_callback_errors() {
    let digest = one_digest();
    let view = digest.view();
    let script = Script::new("keeper.lua", KEEPER);
    let count: usize = call(&script, "keep", &view, ()).unwrap();
    assert_eq!(count, view.flat.node_count());
    for function in ["read_kept", "iterate_kept"] {
        let err = call::<()>(&script, function, &view, ()).unwrap_err();
        assert!(message(&err).contains("after its callback"), "{err}");
    }
}

#[test]
fn a_tree_from_a_failed_callback_is_closed_too() {
    let digest = one_digest();
    let view = digest.view();
    let script = Script::new("keeper.lua", KEEPER);
    let err = call::<()>(&script, "fail", &view, ()).unwrap_err();
    assert!(message(&err).contains("boom"), "{err}");
    let err = call::<()>(&script, "read_kept", &view, ()).unwrap_err();
    assert!(message(&err).contains("after its callback"), "{err}");
}

const PROBE: &str = r#"
local M = { layout = 3 }
function M.parent(t, n) return t:parent(n) end
function M.text(t, n) return t:text(n) end
function M.is(t, n, c) return t:is(n, c) end
function M.unit(t, i) for _ in t:unit_nodes(i) do end end
function M.child_cursor(t, c) local f, s = t:children(0); return f(s, c) end
function M.named_child_cursor(t, c) local f, s = t:named_children(0); return f(s, c) end
function M.nodes_state(t, i, stop)
  local f, s = t:nodes("comment")
  s.i, s.stop = i, stop or s.stop
  return f(s)
end
function M.unit_state(t, i, stop)
  local f, s = t:unit_nodes(0)
  s.i, s.stop = i, stop or s.stop
  return f(s)
end
return M
"#;

#[test]
fn an_out_of_bounds_index_errors() {
    let digest = one_digest();
    let view = digest.view();
    let script = Script::new("probe.lua", PROBE);
    let count = view.flat.node_count();
    for bad in [
        -1.0,
        f64::from(u32::try_from(count).unwrap()),
        0.5,
        f64::NAN,
    ] {
        let err = call::<Option<u32>>(&script, "parent", &view, bad).unwrap_err();
        assert!(message(&err).contains("out of bounds"), "{bad}: {err}");
    }
    let err = call::<String>(&script, "text", &view, count).unwrap_err();
    assert!(message(&err).contains("out of bounds"), "{err}");
    let err = call::<()>(&script, "unit", &view, view.units().len()).unwrap_err();
    assert!(message(&err).contains("out of bounds"), "{err}");
    let err = call::<bool>(&script, "is", &view, (0, "no_such_concept")).unwrap_err();
    assert!(message(&err).contains("no_such_concept"), "{err}");
    assert!(
        call::<Option<u32>>(&script, "parent", &view, 0)
            .unwrap()
            .is_none()
    );
}

// An iterator's control value and state table are the script's to write, so each step
// checks them against the struct rather than reading wherever they point.
#[test]
fn tampered_iterator_state_errors() {
    let digest = one_digest();
    let view = digest.view();
    let script = Script::new("probe.lua", PROBE);
    let count = f64::from(u32::try_from(view.flat.node_count()).unwrap());
    for function in ["child_cursor", "named_child_cursor"] {
        for bad in [count, -1.0 - count, 1e9, f64::NAN] {
            let err = call::<Option<u32>>(&script, function, &view, bad).unwrap_err();
            assert!(
                message(&err).contains("out of bounds"),
                "{function} {bad}: {err}"
            );
        }
    }
    for function in ["nodes_state", "unit_state"] {
        for (i, stop) in [(-1.0, None), (1e9, Some(2e9)), (f64::NAN, None)] {
            let err = call::<Option<u32>>(&script, function, &view, (i, stop)).unwrap_err();
            assert!(
                message(&err).contains("out of bounds"),
                "{function} {i}: {err}"
            );
        }
    }
}

#[test]
fn a_script_targeting_another_layout_is_refused() {
    let digest = one_digest();
    let view = digest.view();
    let other = format!(
        "return {{ layout = {}, f = function() end }}",
        LAYOUT_VERSION + 1
    );
    let err = call::<()>(&Script::new("future.lua", other), "f", &view, ()).unwrap_err();
    assert!(
        matches!(
            err,
            LuaError::Layout {
                declared: Some(_),
                ..
            }
        ),
        "{err}"
    );
    let none = "return { f = function() end }";
    let err = call::<()>(&Script::new("undeclared.lua", none), "f", &view, ()).unwrap_err();
    assert!(
        matches!(err, LuaError::Layout { declared: None, .. }),
        "{err}"
    );
}

#[test]
fn a_missing_function_is_named() {
    let digest = one_digest();
    let view = digest.view();
    let err = call::<()>(&Script::new("probe.lua", PROBE), "absent", &view, ()).unwrap_err();
    assert!(matches!(err, LuaError::MissingFunction { .. }), "{err}");
}

#[test]
fn a_script_loads_once_per_state() {
    let digest = one_digest();
    let view = digest.view();
    let src = r"
        LOADS = (LOADS or 0) + 1
        return { layout = 3, loads = function() return LOADS end }
    ";
    let script = Script::new("counter.lua", src);
    for _ in 0..3 {
        assert_eq!(call::<u32>(&script, "loads", &view, ()).unwrap(), 1);
    }
}

#[test]
fn scripts_cannot_reach_the_ffi() {
    let digest = one_digest();
    let view = digest.view();
    let src = r#"return { layout = 3, f = function() return ffi == nil and not pcall(require, "ffi") end }"#;
    assert!(call::<bool>(&Script::new("ffi.lua", src), "f", &view, ()).unwrap());
}

#[test]
fn walks_run_on_several_rayon_threads() {
    let digests = fixtures();
    let script = walk_script();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    let threads = Mutex::new(BTreeSet::new());
    pool.install(|| {
        digests.par_iter().for_each(|digest| {
            threads
                .lock()
                .unwrap()
                .insert(format!("{:?}", std::thread::current().id()));
            assert_walks_agree(digest, &script);
        });
    });
    let digest = &digests[0];
    let counts = pool.broadcast(|_| {
        let view = digest.view();
        call::<usize>(&Script::new("keeper.lua", KEEPER), "keep", &view, ()).unwrap()
    });
    assert_eq!(counts, vec![digest.tree().node_count(); 4]);
    assert!(!threads.lock().unwrap().is_empty());
}

const NAMES: &str = r#"
local M = { layout = 3 }
local kept
-- Each reference's name, its id, the name its node carries, and the byte length of the
-- source naming it, one per line.
function M.references(t)
  local out = {}
  for i = 0, t:reference_count() - 1 do
    local n, from, to, id = t:reference(i)
    out[#out + 1] = table.concat({ t:name(id), id, tostring(t:node_name(n)), to - from }, "|")
  end
  return table.concat(out, "\n")
end
function M.definition_id(t, s)
  for i = 0, t:definition_count() - 1 do
    local d, _, id = t:definition(i)
    if t:name(id) == s then return id end
  end
end
function M.name(t, id) return t:name(id) end
function M.name_len(t, id) return t:name_len(id) end
function M.name_byte(t, id, k) return t:name_byte(id, k) end
function M.node_name(t, n) return t:node_name(n) end
function M.keep(t) kept = t; return t:name_count() end
function M.read_kept(t, what) return kept[what](kept, 0) end
-- Plants a binding index far outside the columns in scope 0's lookup for name 0.
function M.tampered_scope(t)
  local id = 0
  t:scope_definition(0, id)
  for _, names in pairs(t) do
    if type(names) == "table" and type(names[0]) == "table" and names[0][id] ~= nil then
      names[0][id] = { 1e9 }
    end
  end
  return t:scope_definition(0, id)
end
return M
"#;

fn digest_source(language: &str, file: &str, source: &str) -> FileDigest {
    let registry = Registry::new();
    let profile = registry.language(language).unwrap();
    let compiled = CompiledLanguage::new(profile.clone()).unwrap();
    digest_file(&compiled, &[], &[], Path::new(file), source.as_bytes(), 0).unwrap()
}

// Rust trims a name with `str::trim`, Unicode White_Space included. A PHP name may hold most
// characters past Latin-1, so one ending in U+2003 or U+3000 reaches the host padded, and must
// read as the same name as its unpadded spelling.
#[test]
fn a_name_padded_with_unicode_space_reads_trimmed() {
    let digest = digest_source(
        "php",
        "pad.php",
        "<?php\nfunction f() { return 1; }\nf\u{2003}();\nf\u{3000}();\nf();\n",
    );
    let view = digest.view();
    let script = Script::new("names.lua", NAMES);
    let rows: String = call(&script, "references", &view, ()).unwrap();
    let f: u32 = call(&script, "definition_id", &view, "f").unwrap();
    let calls: Vec<&str> = rows.lines().filter(|r| r.starts_with("f|")).collect();
    // The definition's name and three calls, two of them padded by three bytes.
    let want: Vec<String> = [1, 4, 4, 1]
        .iter()
        .map(|len| format!("f|{f}|{f}|{len}"))
        .collect();
    assert_eq!(calls, want, "{rows}");
}

// A braced template names each placeholder in it, so the template node holds several names
// and carries none itself.
#[test]
fn placeholders_in_one_template_read_their_own_ids() {
    let digest = digest_source(
        "rust",
        "braced.rs",
        "fn f(a: u32, b: u32) -> String {\n    format!(\"{a} and {b}\")\n}\n",
    );
    let view = digest.view();
    let rows: String = call(&Script::new("names.lua", NAMES), "references", &view, ()).unwrap();
    let placeholders: Vec<&str> = rows.lines().filter(|r| r.contains("|nil|")).collect();
    assert_eq!(placeholders, ["a|1|nil|1", "b|2|nil|1"], "{rows}");
    assert!(rows.lines().any(|r| r == "a|1|1|1"), "{rows}");
}

#[test]
fn a_name_id_out_of_range_errors() {
    let digest = one_digest();
    let view = digest.view();
    let script = Script::new("names.lua", NAMES);
    let count: u32 = call(&script, "keep", &view, ()).unwrap();
    assert!(count > 0);
    for function in ["name", "name_len"] {
        for bad in [f64::from(count), -1.0, 0.5] {
            let err = call::<String>(&script, function, &view, bad).unwrap_err();
            assert!(message(&err).contains("name"), "{function} {bad}: {err}");
            assert!(
                message(&err).contains("out of bounds"),
                "{function} {bad}: {err}"
            );
        }
    }
    let len: u32 = call(&script, "name_len", &view, 0).unwrap();
    let err = call::<u8>(&script, "name_byte", &view, (0, len)).unwrap_err();
    assert!(message(&err).contains("out of bounds"), "{err}");
    let err = call::<u8>(&script, "name_byte", &view, (count, 0)).unwrap_err();
    assert!(message(&err).contains("out of bounds"), "{err}");
    let nodes = view.flat.node_count();
    let err = call::<Option<u32>>(&script, "node_name", &view, nodes).unwrap_err();
    assert!(message(&err).contains("out of bounds"), "{err}");
}

#[test]
fn a_kept_tree_reads_no_names() {
    let digest = one_digest();
    let view = digest.view();
    let script = Script::new("names.lua", NAMES);
    let _: u32 = call(&script, "keep", &view, ()).unwrap();
    for what in ["name", "name_len", "node_name"] {
        let err = call::<String>(&script, "read_kept", &view, what).unwrap_err();
        assert!(
            message(&err).contains("after its callback"),
            "{what}: {err}"
        );
    }
}

// A tree object's caches are the script's to write, so a lookup checks every index it reads
// from them against the struct.
#[test]
fn a_tampered_scope_lookup_reads_only_inside_its_columns() {
    let digest = digest_source("python", "scoped.py", "x = 1\n\ndef f():\n    return x\n");
    let view = digest.view();
    let err = call::<Option<u32>>(
        &Script::new("names.lua", NAMES),
        "tampered_scope",
        &view,
        (),
    )
    .unwrap_err();
    assert!(message(&err).contains("out of bounds"), "{err}");
}

// Layout 3 changed what `scope_definition` takes, so a layout 2 script is refused with what
// moved and how to move with it.
#[test]
fn a_layout_2_script_is_told_what_changed() {
    let digest = one_digest();
    let view = digest.view();
    let src = "return { layout = 2, f = function() end }";
    let err = call::<()>(&Script::new("old.lua", src), "f", &view, ()).unwrap_err();
    let text = message(&err);
    assert!(
        text.contains("targets tree layout 2, this build reads layout 3"),
        "{text}"
    );
    for needle in ["scope_definition", "name id", "layout = 3", "t:name_id"] {
        assert!(text.contains(needle), "{needle}: {text}");
    }
}
