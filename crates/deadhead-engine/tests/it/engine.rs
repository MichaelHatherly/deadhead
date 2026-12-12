//! The warm engine against a cold `analyze`: after any edit the engine's findings equal a
//! cold scan of the same tree, while it digests only the files the edit touched and measures
//! again only the near-clone pairs whose sequences changed.

use crate::support;

use std::fs;

use deadhead_core::{Analysis, AnalyzeRequest};
use deadhead_engine::Engine;
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use support::{TODO_LUA, World, append, assert_same, count_files, trust};

const EXTRA_JULIA: &str =
    "\nfunction extra(x)\n    if x > 1\n        return 2\n    end\n    return x\nend\n";

#[test]
fn the_first_update_digests_every_file_and_equals_a_cold_scan() {
    let world = World::full();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    assert_eq!(engine.stats().digests, world.file_count());
    assert_same(engine.analysis(), &world.cold(None));
}

#[test]
fn updates_reuse_compiled_queries_even_when_a_source_changes() {
    let world = World::new();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    assert_eq!(engine.stats().query_compilations, 2);
    engine.update(&engine.paths()).unwrap();
    assert_eq!(engine.stats().query_compilations, 2);
    let edited = world.path("julia/complexity.jl");
    append(&edited, EXTRA_JULIA);
    engine.update(&[edited]).unwrap();
    assert_eq!(engine.stats().query_compilations, 2);
}

#[test]
fn changing_a_profile_query_recompiles_only_its_language() {
    let world = World::new();
    fs::write(
        world.root().join(".deadhead.toml"),
        r#"[languages.python]
queries = "queries"
"#,
    )
    .unwrap();
    let dir = world.root().join("queries");
    fs::create_dir(&dir).unwrap();
    let query = dir.join("python.scm");
    fs::write(&query, "(function_definition) @function\n").unwrap();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    fs::write(&query, "(lambda) @function\n").unwrap();
    engine.update(&[query]).unwrap();
    assert_eq!(engine.stats().query_compilations, 3);
    assert_same(engine.analysis(), &world.cold(None));
}

#[test]
fn editing_one_file_redigests_only_that_file() {
    let world = World::new();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    let before = engine.stats();
    assert_eq!(before.tokenised, world.file_count());
    let edited = world.path("julia/complexity.jl");
    append(&edited, EXTRA_JULIA);
    engine.update(std::slice::from_ref(&edited)).unwrap();
    assert_eq!(engine.stats().digests - before.digests, 1);
    assert_eq!(engine.stats().tokenised - before.tokenised, 1);
    assert_same(engine.analysis(), &world.cold(None));
}

// A path named as changed whose bytes did not change keeps its digest, and a path not named
// is not read.
#[test]
fn a_touched_file_with_unchanged_bytes_keeps_its_digest() {
    let world = World::new();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    let before = engine.stats().digests;
    engine.update(&[world.path("julia/complexity.jl")]).unwrap();
    engine.update(&[]).unwrap();
    assert_eq!(engine.stats().digests, before);
}

#[test]
fn adding_removing_and_renaming_a_file_digest_only_the_new_path() {
    let world = World::new();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();

    let added = world.path("julia/added.jl");
    fs::copy(world.path("julia/near_miss.jl"), &added).unwrap();
    let before = engine.stats().digests;
    engine.update(std::slice::from_ref(&added)).unwrap();
    assert_eq!(engine.stats().digests - before, 1);
    assert_same(engine.analysis(), &world.cold(None));

    let removed = world.path("python/clean.py");
    fs::remove_file(&removed).unwrap();
    let before = engine.stats().digests;
    engine.update(std::slice::from_ref(&removed)).unwrap();
    assert_eq!(engine.stats().digests - before, 0);
    assert_same(engine.analysis(), &world.cold(None));

    let (from, to) = (world.path("julia/flags.jl"), world.path("julia/moved.jl"));
    fs::rename(&from, &to).unwrap();
    let before = engine.stats().digests;
    engine.update(&[from, to]).unwrap();
    assert_eq!(engine.stats().digests - before, 1);
    assert_same(engine.analysis(), &world.cold(None));
}

// A retuned band moves the config fingerprint every digest carries; a comment in the same
// file resolves to the same config and keeps them all.
#[test]
fn a_config_edit_redigests_what_its_fingerprint_reaches() {
    let world = World::new();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    let toml = world.root().join(".deadhead.toml");
    fs::write(&toml, "[bands]\ncyclomatic = [1, 2]\n").unwrap();
    let before = engine.stats().digests;
    engine.update(std::slice::from_ref(&toml)).unwrap();
    assert_eq!(engine.stats().digests - before, world.file_count());
    assert_same(engine.analysis(), &world.cold(None));

    fs::write(&toml, "# tuned\n[bands]\ncyclomatic = [1, 2]\n").unwrap();
    let before = engine.stats().digests;
    engine.update(std::slice::from_ref(&toml)).unwrap();
    assert_eq!(engine.stats().digests - before, 0);
}

// A pattern rule's query is read per language, so editing the Julia one re-digests the Julia
// files alone.
#[test]
fn a_pattern_query_edit_redigests_its_language_alone() {
    let world = World::new();
    fs::write(
        world.root().join(".deadhead.toml"),
        "[patterns.call_site]\nmessage = \"m\"\n",
    )
    .unwrap();
    let dir = world.root().join(".deadhead/patterns");
    fs::create_dir_all(&dir).unwrap();
    let query = dir.join("julia.patterns.scm");
    fs::write(&query, "((call_expression) @call_site)\n").unwrap();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    assert_same(engine.analysis(), &world.cold(None));

    fs::write(&query, "((call_expression (identifier) @call_site))\n").unwrap();
    let before = engine.stats().digests;
    engine.update(std::slice::from_ref(&query)).unwrap();
    let julia = count_files(&world.path("julia"));
    assert_eq!(engine.stats().digests - before, julia);
    assert_same(engine.analysis(), &world.cold(None));
}

// A script edit and a change of trust both change the scripts the rules run, which every
// digest is keyed by.
#[test]
fn a_script_edit_or_a_trust_change_redigests_every_file() {
    let world = World::new();
    fs::create_dir_all(world.root().join("lint")).unwrap();
    let script = world.root().join("lint/todo.lua");
    fs::write(&script, TODO_LUA).unwrap();
    fs::write(
        world.root().join(".deadhead.toml"),
        "[scripts.todo_left]\nscript = \"lint/todo.lua\"\n",
    )
    .unwrap();
    let files = world.file_count();
    let untrusted = LuaHost::new(trust(&world, false));
    let trusted = LuaHost::new(trust(&world, true));

    let mut engine = Engine::new(world.request(Some(&untrusted)), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    assert_eq!(engine.analysis().findings.skipped_scripts().len(), 1);
    assert_same(engine.analysis(), &world.cold(Some(&untrusted)));

    engine.set_scripts(Some(&trusted));
    let before = engine.stats().digests;
    engine.update(&[]).unwrap();
    assert_eq!(engine.stats().digests - before, files);
    assert_eq!(engine.analysis().findings.skipped_scripts(), []);
    assert_same(engine.analysis(), &world.cold(Some(&trusted)));

    fs::write(&script, TODO_LUA.replace("TODO", "FIXME")).unwrap();
    let edited = LuaHost::new(trust(&world, true));
    engine.set_scripts(Some(&edited));
    let before = engine.stats().digests;
    engine.update(std::slice::from_ref(&script)).unwrap();
    assert_eq!(engine.stats().digests - before, files);
    assert_same(engine.analysis(), &world.cold(Some(&edited)));
}

// The pair cache keys an LCS by the two sequences compared: an edit away from every clone
// measures no pair again, and an edit to one near miss measures only pairs it is in.
#[test]
fn the_near_clone_cache_measures_only_pairs_an_edit_touched() {
    let world = World::new();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    let cold = engine.stats().lcs_evaluations;
    assert!(cold > 0);

    let unrelated = world.path("julia/complexity.jl");
    append(&unrelated, EXTRA_JULIA);
    engine.update(std::slice::from_ref(&unrelated)).unwrap();
    assert_eq!(engine.stats().lcs_evaluations, cold);
    assert_same(engine.analysis(), &world.cold(None));

    let near = world.path("julia/near_miss.jl");
    let source = fs::read_to_string(&near).unwrap();
    fs::write(
        &near,
        source.replacen("sort!(lines)", "sort!(lines)\n    unique!(lines)", 1),
    )
    .unwrap();
    engine.update(std::slice::from_ref(&near)).unwrap();
    let measured = engine.stats().lcs_evaluations - cold;
    assert!(measured > 0 && measured < cold, "{measured} of {cold}");
    assert_same(engine.analysis(), &world.cold(None));
}

/// `render_left` from the near-miss fixture renamed, a third member for its cluster with the
/// features of one already there.
const RENDER_COPY: &str = "
function render_copy(node, depth)
    pad = repeat(\"  \", depth)
    label = pad * node.name
    children = node.kids
    lines = [label]
    for kid in children
        push!(lines, render_copy(kid, depth + 1))
    end
    return join(lines, \"\\n\")
end
";

/// The Julia units of each near-clone cluster.
fn near_duplicate_units(analysis: &Analysis) -> Vec<Vec<String>> {
    analysis
        .findings
        .iter()
        .filter(|f| f.metric == "near_duplicate")
        .map(|f| {
            let julia = f.locations.iter().filter(|l| l.file.contains("/julia/"));
            julia.map(|l| l.unit.clone()).collect()
        })
        .collect()
}

/// Whether `unit` is in one of the engine's near-clone clusters.
fn in_a_cluster(engine: &Engine<'_, Registry>, unit: &str) -> bool {
    near_duplicate_units(engine.analysis())
        .iter()
        .any(|units| units.iter().any(|u| u == unit))
}

// Edits that make near-clone pairs, one growing a unit through size bands until its pairs
// break, and one rewriting a unit away from its pair: after each the engine equals a cold
// scan. A copy of a unit already scanned joins its cluster without a query, and a new near
// miss is queried alone.
#[test]
fn near_clone_edits_equal_a_cold_scan_and_query_only_changed_units() {
    let world = World::new();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    let cold_queries = engine.stats().near_queries;

    let other = world.path("julia/complexity.jl");
    append(&other, RENDER_COPY);
    let before = engine.stats().near_queries;
    engine.update(std::slice::from_ref(&other)).unwrap();
    assert_same(engine.analysis(), &world.cold(None));
    assert!(in_a_cluster(&engine, "render_copy"));
    assert_eq!(engine.stats().near_queries, before);

    let near_copy = RENDER_COPY.replace("render_copy", "render_near").replace(
        "    return join",
        "    filter!(isempty, lines)\n    return join",
    );
    append(&other, &near_copy);
    let before = engine.stats().near_queries;
    engine.update(std::slice::from_ref(&other)).unwrap();
    assert_same(engine.analysis(), &world.cold(None));
    assert!(in_a_cluster(&engine, "render_near"));
    let queried = engine.stats().near_queries - before;
    assert!(
        queried > 0 && queried * 10 < cold_queries,
        "{queried} of {cold_queries}"
    );

    let near = world.path("julia/near_miss.jl");
    let source = fs::read_to_string(&near).unwrap();
    for k in [1, 3, 8, 40] {
        let grown = "\n    sort!(lines)".repeat(k);
        let edited = source.replacen("    sort!(lines)", &format!("    sort!(lines){grown}"), 1);
        fs::write(&near, edited).unwrap();
        engine.update(std::slice::from_ref(&near)).unwrap();
        assert_same(engine.analysis(), &world.cold(None));
    }
    assert!(!in_a_cluster(&engine, "render_right"));

    let broken = source.replace("label = pad * node.title", "return depth");
    fs::write(&near, broken).unwrap();
    engine.update(std::slice::from_ref(&near)).unwrap();
    assert_same(engine.analysis(), &world.cold(None));
}

// An update that changes no digest and no scan input keeps the last analysis without running
// the corpus stages: a touched file outside the corpus, a config comment. A code edit, a new
// file and a configured library, which the stages read from disk, each run them.
#[test]
fn an_update_that_changes_no_input_keeps_the_last_analysis() {
    let world = World::new();
    let mut engine = Engine::new(world.request(None), Registry::new()).unwrap();
    engine.update(&[]).unwrap();
    let scans = engine.stats().scans;
    assert_eq!(scans, 1);

    let notes = world.root().join("NOTES.md");
    fs::write(&notes, "notes\n").unwrap();
    engine.update(std::slice::from_ref(&notes)).unwrap();
    let toml = world.root().join(".deadhead.toml");
    fs::write(&toml, "# nothing set\n").unwrap();
    engine.update(std::slice::from_ref(&toml)).unwrap();
    assert_eq!(engine.stats().scans, scans);
    assert_same(engine.analysis(), &world.cold(None));

    let edited = world.path("julia/complexity.jl");
    append(&edited, EXTRA_JULIA);
    engine.update(std::slice::from_ref(&edited)).unwrap();
    assert_eq!(engine.stats().scans, scans + 1);
    assert_same(engine.analysis(), &world.cold(None));

    let empty = world.path("julia/empty.jl");
    fs::write(&empty, "").unwrap();
    engine.update(std::slice::from_ref(&empty)).unwrap();
    assert_eq!(engine.stats().scans, scans + 2);
    assert_same(engine.analysis(), &world.cold(None));

    fs::write(&toml, "[libraries.own]\npath = \"src/python\"\n").unwrap();
    engine.update(std::slice::from_ref(&toml)).unwrap();
    engine.update(&[]).unwrap();
    assert_eq!(engine.stats().scans, scans + 4);
    assert_same(engine.analysis(), &world.cold(None));
}

#[test]
fn an_engine_reports_the_same_at_any_thread_count() {
    let world = World::new();
    let run = |threads| {
        let request = AnalyzeRequest {
            threads: Some(threads),
            ..world.request(None)
        };
        let mut engine = Engine::new(request, Registry::new()).unwrap();
        engine.update(&[]).unwrap();
        let edited = world.path("python/complexity.py");
        let original = fs::read_to_string(&edited).unwrap();
        fs::write(
            &edited,
            format!("{original}\ndef extra(x):\n    return x\n"),
        )
        .unwrap();
        let warm = engine
            .update(std::slice::from_ref(&edited))
            .unwrap()
            .clone();
        fs::write(&edited, original).unwrap();
        warm
    };
    let one = run(1);
    let four = run(4);
    assert_same(&one, &four);
    assert!(!one.findings.is_empty());
}
