//! The structural hashes clone detection reads off a digest, and the floors an anchor must
//! clear. Ports the unit-level items of Dendro.jl's `test/clones.jl`; the corpus-level ones
//! run against the shipped grammars in `deadhead-grammars/tests/it/clones.rs`.

use std::path::Path;

use deadhead_core::{
    CloneUnit, ConceptName, FileDigest, LCS_CAP, LanguageProfile, Location, NodeId, ScanRules,
    anchor_floor, clone_similarity, digest_file, lcs_length, multiset_overlap, pair_similarity,
    sorted_prefix, unit_floor, unit_subtrees,
};

const JULIA_QUERY: &str = include_str!("../../../deadhead-grammars/queries/julia.scm");

fn julia(src: &str) -> FileDigest {
    let lang: tree_sitter::Language = tree_sitter_julia::LANGUAGE.into();
    let lang = crate::support::queries::compiled(LanguageProfile::new(
        "julia",
        &["jl"],
        lang,
        JULIA_QUERY,
    ));
    digest_file(
        lang,
        ScanRules::default(),
        Path::new("a.jl"),
        src.as_bytes(),
    )
    .unwrap()
}

/// The hash and named-node count of the file's only unit.
fn whole(d: &FileDigest) -> (u64, usize) {
    let [unit] = d.index().units() else {
        panic!("expected one unit")
    };
    let s = d.subtrees();
    (s.hash(unit.node()), s.size(unit.node()))
}

// A hash folds node types in order, so identifiers and literals drop out (Type-2 clones)
// while the shape stays.
#[test]
fn a_renamed_copy_hashes_alike_and_a_reshaped_one_does_not() {
    let f = julia("function f(x)\n    y = x + 1\n    return y * 2\nend\n");
    let g = julia("function g(total)\n    acc = total + 99\n    return acc * 7\nend\n");
    let h = julia("function h(x)\n    y = x + 1\n    return y\nend\n");
    assert_eq!(whole(&f), whole(&g));
    assert_ne!(whole(&f).0, whole(&h).0);
}

// Order is shape: swapping two differently shaped statements changes the hash.
#[test]
fn a_subtree_hash_reads_its_children_in_order() {
    let a = julia("function f(x)\n    y = x + 1\n    g(y)\nend\n");
    let b = julia("function f(x)\n    g(y)\n    y = x + 1\nend\n");
    assert_eq!(whole(&a).1, whole(&b).1);
    assert_ne!(whole(&a).0, whole(&b).0);
}

// A nested callable is its own unit, so its enclosing function hashes and counts as if it
// were not there.
#[test]
fn a_nested_callable_stays_out_of_its_parents_subtree() {
    let nested = julia("function f(x)\n    function h()\n        1\n    end\n    x\nend\n");
    let bare = julia("function f(x)\n    x\nend\n");
    let s = nested.subtrees();
    let outer = nested.index().units()[0].node();
    assert_eq!((s.hash(outer), s.size(outer)), whole(&bare));
}

// The size is the named-node count, and a unit's subtrees are its named nodes in pre-order,
// stopping at a nested callable.
#[test]
fn unit_subtrees_are_the_units_named_nodes_in_pre_order() {
    let d = julia("function f(x)\n    function h()\n        1\n    end\n    x\nend\n");
    let view = d.view();
    let outer = &d.index().units()[0];
    let nodes = unit_subtrees(&view, outer);
    assert_eq!(nodes[0], outer.node());
    assert!(nodes.windows(2).all(|w| w[0] < w[1]));
    assert!(nodes.iter().all(|&n| d.tree().is_named(n)));
    assert!(!nodes[1..].iter().any(|&n| d.index().is_function(n)));
    assert_eq!(nodes.len(), d.subtrees().size(outer.node()));
}

// A control-free function's body clears twice the floor, so the floor adds the named nodes
// outside the body: the function node and its signature.
#[test]
fn unit_floor_raises_the_floor_for_a_control_free_function() {
    let trivial = julia("function normalize(x::Symbol)\n    y = [x]\n    y\nend\n");
    let view = trivial.view();
    let node = trivial.index().units()[0].node();
    let body = view.function_body(node).unwrap();
    let signature = trivial.subtrees().size(node) - trivial.subtrees().size(body);
    assert_eq!(unit_floor(&view, node, 10), Some(20 + signature));

    let control = julia("guard_a(v) = v > 0 ? v : zero(v)\n");
    let node = control.index().units()[0].node();
    assert_eq!(unit_floor(&control.view(), node, 10), Some(10));
}

// A control-free function of one statement is a lone statement, whatever its size.
#[test]
fn unit_floor_never_anchors_a_control_free_lone_statement() {
    let floor = |src: &str| {
        let d = julia(src);
        let node = d.index().units()[0].node();
        unit_floor(&d.view(), node, 10)
    };
    assert_eq!(floor("_normalize_syms(x::Symbol) = [x]\n"), None);
    assert_eq!(
        floor("function f(x)\n    # a comment is no statement\n    g(x)\nend\n"),
        None
    );
}

// A block anchors at twice the floor; an expression or a lone statement never anchors.
#[test]
fn anchor_floor_admits_functions_and_blocks_only() {
    let d = julia("function f(x)\n    if x > 0\n        x = x + 1\n    end\n    x\nend\n");
    let view = d.view();
    let unit = d.index().units()[0].node();
    assert_eq!(anchor_floor(&view, unit, 10), Some(10));
    let body = &d.index()[ConceptName::Body];
    let block = body.nodes()[0];
    assert_eq!(anchor_floor(&view, block, 10), Some(20));
    let lone = (0..d.tree().node_count())
        .map(|i| NodeId::new(u32::try_from(i).unwrap()))
        .find(|&n| d.tree().kind_name(n) == "binary_expression")
        .unwrap();
    assert_eq!(anchor_floor(&view, lone, 10), None);
}

// A parse error is a named node whose symbol lies outside the grammar's symbol table; it
// hashes like any other node, and two copies of the same broken shape hash alike.
#[test]
fn a_parse_error_hashes_like_any_other_node() {
    let a = julia("function f(x)\n    y = x +\nend\n");
    let b = julia("function g(t)\n    z = t +\nend\n");
    let error = |d: &FileDigest| {
        (0..d.tree().node_count())
            .map(|i| NodeId::new(u32::try_from(i).unwrap()))
            .find(|&n| d.tree().kind_name(n) == "ERROR")
    };
    let (ea, eb) = (error(&a).unwrap(), error(&b).unwrap());
    assert_eq!(a.subtrees().hash(ea), b.subtrees().hash(eb));
}

// Near-miss scoring: the LCS verdict and the bounds that prefilter it.

#[test]
#[allow(clippy::float_cmp)] // the scores are exact ratios of small counts
fn clone_similarity_is_order_aware_and_asymmetric() {
    assert_eq!(clone_similarity(&[1, 2, 3, 4], &[1, 2, 3, 4]), 1.0);
    assert_eq!(clone_similarity(&[1, 2], &[7, 8]), 0.0);
    assert_eq!(clone_similarity(&[], &[]), 0.0);
    // One inserted node costs proportionally: LCS 4 of the longer length 5.
    assert_eq!(clone_similarity(&[1, 2, 3, 4], &[1, 2, 9, 3, 4]), 0.8);
    // A reversal shares one element in sequence, where a multiset overlap shares all three.
    assert_eq!(clone_similarity(&[1, 2, 3], &[3, 2, 1]), 1.0 / 3.0);
    // A short fragment inside a long one scores against the longer length.
    assert_eq!(
        clone_similarity(&[1, 2], &[1, 2, 9, 9, 9, 9, 9, 9, 9, 9]),
        0.2
    );
}

// A common subsequence is a sub-multiset of both sides, so the overlap never sits below the
// LCS: that inequality is what lets the pass skip the DP on a pair that falls short.
#[test]
fn multiset_overlap_bounds_the_lcs_it_prefilters() {
    let cases: [(&[u64], &[u64]); 7] = [
        (&[1, 2, 3, 4], &[1, 2, 3, 4]),
        (&[1, 2, 3], &[3, 2, 1]),
        (&[1, 1, 2], &[1, 2, 2]),
        (&[1, 2], &[7, 8]),
        (&[], &[1, 2]),
        (&[5, 5, 5], &[5]),
        (&[1, 2, 3, 4], &[1, 2, 9, 3, 4]),
    ];
    for (a, b) in cases {
        let bound = multiset_overlap(&sorted_prefix(a), &sorted_prefix(b));
        assert!(bound >= lcs_length(a, b), "{a:?} {b:?}");
    }
    assert_eq!(multiset_overlap(&[1, 2, 3], &[1, 2, 3]), 3);
    assert_eq!(lcs_length(&[1, 2, 3], &[3, 2, 1]), 1);
    // A repeat counts once per copy present on both sides.
    assert_eq!(multiset_overlap(&[1, 1, 1], &[1, 1]), 2);
}

// The bound has to be taken over the elements the LCS reads, the first `LCS_CAP`, not the
// smallest `LCS_CAP`; a descending fixture tells the two apart.
#[test]
#[allow(clippy::float_cmp)] // the scores are exact ratios of small counts
fn sorted_prefix_reads_the_elements_the_lcs_compares() {
    let cap = u64::try_from(LCS_CAP).unwrap();
    let long: Vec<u64> = (1..=cap + 50).rev().collect();
    let mut head = long[..LCS_CAP].to_vec();
    head.sort_unstable();
    let mut all = long.clone();
    all.sort_unstable();
    assert_eq!(sorted_prefix(&long), head);
    assert_ne!(sorted_prefix(&long), all[..LCS_CAP]);
    assert_eq!(sorted_prefix(&[3, 1, 2]), [1, 2, 3]);
    assert_eq!(sorted_prefix(&[]), [] as [u64; 0]);

    // Read fewer elements than the LCS does and the overlap stops being an upper bound.
    let a: Vec<u64> = (1000..1400).chain(1..=100).collect();
    let b: Vec<u64> = (1000..1400).chain(501..=600).collect();
    assert!(multiset_overlap(&sorted_prefix(&a), &sorted_prefix(&b)) >= lcs_length(&a, &b));
    assert_eq!(clone_similarity(&a, &b), 1.0);
    let smallest = |v: &[u64]| {
        let mut s = v.to_vec();
        s.sort_unstable();
        s.truncate(LCS_CAP);
        s
    };
    assert!(multiset_overlap(&smallest(&a), &smallest(&b)) < lcs_length(&a, &b));
}

fn clone_unit(sequence: Vec<u64>) -> CloneUnit<'static> {
    CloneUnit {
        language: "julia",
        location: Location::new("f.jl", 1, "u"),
        suppressed: false,
        sorted: sorted_prefix(&sequence),
        size: sequence.len(),
        histogram: vec![("node", u32::try_from(sequence.len()).unwrap())],
        sequence,
        digest: 0,
    }
}

// `0.55 * 100` is 55.00000000000001, so a bound compared against the product would skip a
// pair whose LCS of exactly 55 the verdict's `55 / 100` clears.
#[test]
#[allow(clippy::float_cmp)] // the scores are exact ratios of small counts
fn a_bound_sitting_exactly_on_the_cutoff_is_not_skipped() {
    let shared: Vec<u64> = (1..=55).collect();
    let a: Vec<u64> = shared.iter().copied().chain(100..=144).collect();
    let b: Vec<u64> = shared.iter().copied().chain(200..=244).collect();
    assert_eq!(lcs_length(&a, &b), 55);
    assert_eq!(clone_similarity(&a, &b), 0.55);
    assert_eq!(pair_similarity(&clone_unit(a), &clone_unit(b), 0.55), 0.55);
}
