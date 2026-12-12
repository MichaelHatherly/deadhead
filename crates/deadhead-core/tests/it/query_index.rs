use crate::support::indexed::{Indexed, JULIA_QUERY, PYTHON_QUERY, index};
use deadhead_core::{ConceptName, ConceptQuery, FlatTree, QueryIndex, QueryIndexError};

fn julia() -> tree_sitter::Language {
    tree_sitter_julia::LANGUAGE.into()
}

fn python() -> tree_sitter::Language {
    tree_sitter_python::LANGUAGE.into()
}

fn unit_texts<'s>(flat: &FlatTree, index: &QueryIndex, source: &'s str) -> Vec<&'s str> {
    index
        .units()
        .iter()
        .map(|u| {
            let first = flat.byte_range(u.nodes()[0]).start;
            let last = flat.byte_range(*u.nodes().last().unwrap()).end;
            &source[first..last]
        })
        .collect()
}

#[test]
fn query_index_identifies_functions_and_concepts_julia() {
    let src = "function f(x)\n    # TODO\n    if x > 0 && x < 9\n        g(x)\n    end\nend\ng(y) = y && y\n";
    let Indexed { flat, index: i, .. } = index("julia", &julia(), JULIA_QUERY, src);

    // Both definitions, in source order: the full form and the short form.
    let texts = unit_texts(&flat, &i, src);
    assert_eq!(texts.len(), 2);
    assert!(texts[0].starts_with("function f(x)"));
    assert_eq!(texts[1], "g(y) = y && y");
    let units = i.units();
    assert_eq!((units[0].firstline(), units[0].lastline()), (1, 6));
    assert_eq!((units[1].firstline(), units[1].lastline()), (7, 7));

    // The short form is tagged as such; the full form is not.
    let short = &i[ConceptName::ShortFunction];
    assert!(short.contains(units[1].node()));
    assert!(!short.contains(units[0].node()));
    assert!(i.is_function(units[0].node()) && i.is_function(units[1].node()));

    // One `if` (a decision and a nesting construct), one comment, and two `&&` operators
    // across the two functions.
    assert_eq!(i[ConceptName::Decision].len(), 1);
    assert_eq!(i[ConceptName::Nesting].len(), 1);
    assert_eq!(i[ConceptName::Comment].len(), 1);
    assert_eq!(i[ConceptName::ShortCircuit].len(), 2);
}

#[test]
fn query_index_short_circuit_is_text_filtered_python() {
    // Python's `and`/`or` are anonymous keyword tokens; the query tags exactly those.
    let src = "def f(x):\n    return x and y or z\n";
    let Indexed { flat, index: i, .. } = index("python", &python(), PYTHON_QUERY, src);
    let mut texts: Vec<_> = i[ConceptName::ShortCircuit]
        .nodes()
        .iter()
        .map(|&n| flat.text(n, src).trim())
        .collect();
    texts.sort_unstable();
    assert_eq!(texts, ["and", "or"]);
}

#[test]
fn match_predicates_filter_captures_python() {
    // `#match?` and `#eq?` decide broadness: a bare `except:` and `except BaseException`
    // are broad, `except ValueError` is not.
    let src = "try:\n    f()\nexcept ValueError:\n    pass\nexcept BaseException:\n    pass\nexcept:\n    pass\n";
    let Indexed { flat, index: i, .. } = index("python", &python(), PYTHON_QUERY, src);
    let texts: Vec<_> = i[ConceptName::BroadCatch]
        .nodes()
        .iter()
        .map(|&n| flat.text(n, src))
        .collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(texts.contains(&"BaseException"));
    assert!(texts.iter().any(|t| t.starts_with("except:")));
}

#[test]
fn concept_nodes_are_sorted_and_deduplicated() {
    // Two patterns tag the same node for one concept; the concept holds it once.
    let src = "f(x) = x\n";
    let q = "(assignment) @decision\n(assignment . (call_expression)) @decision\n";
    let Indexed { index: i, .. } = index("julia", &julia(), q, src);
    assert_eq!(i[ConceptName::Decision].len(), 1);
    let src = "a = 1\nb = 2\nc = 3\n";
    let Indexed { index: i, .. } = index("julia", &julia(), "(assignment) @decision", src);
    let nodes = i[ConceptName::Decision].nodes();
    assert_eq!(nodes.len(), 3);
    assert!(nodes.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn toplevel_runs_become_units_between_definitions_julia() {
    let src = "x = 1\ny = 2\nfunction f()\nend\n# note\nstruct S end\nz = 3\n";
    let Indexed { flat, index: i, .. } = index("julia", &julia(), JULIA_QUERY, src);
    assert_eq!(
        unit_texts(&flat, &i, src),
        ["x = 1\ny = 2", "function f()\nend", "z = 3"]
    );
    let lines: Vec<_> = i
        .units()
        .iter()
        .map(|u| (u.firstline(), u.lastline()))
        .collect();
    assert_eq!(lines, [(1, 2), (3, 4), (7, 7)]);
    assert_eq!(i.units()[0].nodes().len(), 2);
    assert!(!i.is_function(i.units()[0].node()));
}

#[test]
fn def_name_is_keyed_by_its_holding_node_julia() {
    let src = "Base.show(io, x) = nothing\n";
    let Indexed { flat, index: i, .. } = index("julia", &julia(), JULIA_QUERY, src);
    let def = i[ConceptName::DefName].nodes();
    assert_eq!(def.len(), 1);
    assert_eq!(flat.text(def[0], src), "show");
    let holder = flat.parent(def[0]).unwrap();
    assert_eq!(i.def_name_held_by(holder), Some(def[0]));
    assert_eq!(i.def_name_held_by(flat.root()), None);
}

/// Asserts the Python concept query `query` is refused for its `predicate`.
fn assert_unsupported_predicate(query: &str, predicate: &str) {
    let err = ConceptQuery::new(&python(), query).unwrap_err();
    assert!(
        matches!(err, QueryIndexError::UnsupportedPredicate(ref p) if p == predicate),
        "{query}: {err:?}"
    );
}

#[test]
fn an_unknown_capture_name_is_an_error() {
    let err = ConceptQuery::new(&julia(), "(identifier) @nonsense").unwrap_err();
    assert!(matches!(err, QueryIndexError::UnknownCapture(ref n) if n == "nonsense"));
}

#[test]
fn a_helper_capture_filters_a_match_and_tags_nothing() {
    // A `_`-prefixed capture exists for a text predicate to read; it files no node.
    let query = "((call function: (identifier) @name) @_call (#not-match? @_call \"skip\"))";
    let src = "f(1)\ng(skip)\n";
    let Indexed { flat, index: i, .. } = index("python", &python(), query, src);
    let names: Vec<_> = i[ConceptName::Name]
        .nodes()
        .iter()
        .map(|&n| flat.text(n, src))
        .collect();
    assert_eq!(names, ["f"]);
    assert!(ConceptQuery::new(&python(), query).is_ok());
}

#[test]
fn a_general_predicate_is_an_error() {
    // The text predicates run inside tree-sitter; anything else would be silently ignored.
    assert_unsupported_predicate(
        "((identifier) @name (#has-ancestor? @name call))",
        "has-ancestor?",
    );
}

#[test]
fn an_any_text_predicate_is_an_error() {
    // tree-sitter keeps every match of the `any-` forms, and a concept query runs no registry.
    assert_unsupported_predicate(
        "((block (expression_statement (identifier) @name)+) (#any-eq? @name \"x\"))",
        "any-eq?",
    );
}

#[test]
fn every_concept_name_round_trips_through_its_capture() {
    for &c in ConceptName::ALL {
        assert_eq!(ConceptName::from_capture(c.capture()), Some(c));
    }
    assert_eq!(ConceptName::from_capture("catch"), Some(ConceptName::Catch));
    assert_eq!(ConceptName::from_capture("function"), None);
}

#[test]
fn node_ids_map_every_native_node() {
    let src = "module M\nfunction f(x)\n    x && (y || z)\nend\nf() = ()\nend\n";
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&julia()).unwrap();
    let tree = parser.parse(src, None).unwrap();
    let flat = FlatTree::from_tree(&tree);
    let mut cursor = tree.walk();
    let mut expected = 0u32;
    'walk: loop {
        assert_eq!(flat.id_of(cursor.node()).get(), expected);
        expected += 1;
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    assert_eq!(expected as usize, flat.node_count());
}
