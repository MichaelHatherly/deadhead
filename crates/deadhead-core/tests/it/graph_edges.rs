use crate::support::indexed::{Indexed, julia, python};
use std::collections::{BTreeMap, BTreeSet};

use deadhead_core::{COHESION_UBIQUITY, binding_groups, binding_reference_edges, callees_by_unit};

impl Indexed {
    fn name(&self, u: usize) -> String {
        self.view().unit_name(&self.index.units()[u]).to_owned()
    }

    /// The reference edges as `(referrer, definition) => count`, by unit name.
    fn edges(&self) -> BTreeMap<(String, String), usize> {
        binding_reference_edges(&self.view())
            .into_iter()
            .map(|((a, b), w)| ((self.name(a), self.name(b)), w))
            .collect()
    }

    /// The callables grouped into the components `binding_groups` joins them into, by
    /// name, each component sorted and the components ordered by their first member.
    fn components(&self, ubiquity: f64) -> Vec<Vec<String>> {
        let v = self.view();
        let units = self.index.units();
        let mut root: Vec<usize> = (0..units.len()).collect();
        for group in binding_groups(&v, ubiquity) {
            let members: Vec<_> = group
                .into_iter()
                .filter(|&u| v.is_callable(&units[u]))
                .collect();
            for w in members.windows(2) {
                let (a, b) = (find(&root, w[0]), find(&root, w[1]));
                root[a.max(b)] = a.min(b);
            }
        }
        let mut out: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for (u, unit) in units.iter().enumerate() {
            if v.is_callable(unit) {
                let r = find(&root, u);
                out.entry(r).or_default().push(self.name(u));
            }
        }
        out.into_values().collect()
    }

    fn cohesive(&self) -> bool {
        self.components(COHESION_UBIQUITY).len() <= 1
    }
}

fn edge(a: &str, b: &str) -> ((String, String), usize) {
    ((a.to_owned(), b.to_owned()), 1)
}

fn names(groups: &[&[&str]]) -> Vec<Vec<String>> {
    groups
        .iter()
        .map(|g| g.iter().map(|&s| s.to_owned()).collect())
        .collect()
}

#[test]
fn a_reference_edge_points_from_the_referrer_to_the_definition() {
    let i = julia("helper() = 1\none() = helper()\ntwo() = helper()\n");
    // Both callers name `helper`, and neither names the other.
    assert_eq!(
        i.edges(),
        BTreeMap::from([edge("one", "helper"), edge("two", "helper")])
    );
}

#[test]
fn a_file_scope_definition_is_a_reference_edge_target_of_its_own() {
    let i = julia("const X = 1\none() = X\ntwo() = X\n");
    // `X` is a unit but not a callable; here it is the node both readers point at.
    assert_eq!(
        i.edges(),
        BTreeMap::from([edge("one", "X"), edge("two", "X")])
    );
}

#[test]
fn a_reference_edge_counts_every_reference() {
    let i = julia("helper() = 1\nboth() = helper() + helper()\n");
    assert_eq!(
        i.edges(),
        BTreeMap::from([(("both".to_owned(), "helper".to_owned()), 2)])
    );
}

#[test]
fn a_units_references_to_itself_draw_no_reference_edge() {
    let i = julia("countdown(x) = x > 0 ? countdown(x - 1) : 0\n");
    assert!(binding_reference_edges(&i.view()).is_empty());
}

#[test]
fn binding_groups_split_a_file_into_independent_concerns_julia() {
    let i = julia(
        "ha(x) = x + 1\na1(p) = ha(p)\na2(p) = ha(p) + 1\nhb(y) = y * 2\nb1(q) = hb(q)\nb2(q) = hb(q) + 1\n",
    );
    assert_eq!(
        i.components(COHESION_UBIQUITY),
        names(&[&["ha", "a1", "a2"], &["hb", "b1", "b2"]])
    );
}

#[test]
fn binding_groups_split_a_file_into_independent_concerns_python() {
    let i = python(
        "def ha(x):\n    return x + 1\ndef a1(p):\n    return ha(p)\ndef a2(p):\n    return ha(p) + 1\ndef hb(y):\n    return y * 2\ndef b1(q):\n    return hb(q)\ndef b2(q):\n    return hb(q) + 1\n",
    );
    assert_eq!(
        i.components(COHESION_UBIQUITY),
        names(&[&["ha", "a1", "a2"], &["hb", "b1", "b2"]])
    );
}

#[test]
fn binding_groups_join_a_cohesive_file() {
    let i = julia("h(x) = x + 1\nf1(p) = h(p)\nf2(p) = h(p) + h(p)\nf3(p) = h(f1(p))\n");
    assert!(i.cohesive());
}

#[test]
fn binding_groups_ubiquity_drop_separates_concerns_sharing_a_utility() {
    // Every function also reads `FOO`: kept, it folds the two concerns into one; dropped
    // as cross-cutting, the two concerns come back.
    let i = julia(
        "const FOO = 1\nha(x) = x + FOO\na1(p) = ha(p) + FOO\nhb(y) = y + FOO\nb1(q) = hb(q) + FOO\n",
    );
    assert_eq!(i.components(1.0).len(), 1);
    assert_eq!(i.components(0.5), names(&[&["ha", "a1"], &["hb", "b1"]]));
}

#[test]
fn binding_groups_pair_a_nested_callable_with_its_enclosing_one() {
    // `inner` names nothing `outer` names, so only the nesting joins them.
    let i = julia("function outer(x)\n    inner(y) = y\n    return 1\nend\n");
    assert!(i.cohesive());
}

#[test]
fn binding_groups_link_python_methods_through_self() {
    assert!(
        python("class Store:\n    def __init__(self):\n        self.count = 0\n    def bump(self):\n        self.count += 1\n    def reset(self):\n        self.count = 0\n")
            .cohesive()
    );
    assert!(
        python("class Runner:\n    def start(self):\n        return list(map(lambda n: self.step(n), [1]))\n    def step(self, n):\n        return n\n")
            .cohesive()
    );
    // A field binds in its own class: two classes sharing a field name stay apart.
    assert!(
        !python("class A:\n    def __init__(self):\n        self.v = 0\n    def read(self):\n        return self.v\nclass B:\n    def __init__(self):\n        self.v = 0\n    def read(self):\n        return self.v\n")
            .cohesive()
    );
}

fn callees(i: &Indexed) -> Vec<BTreeSet<&str>> {
    callees_by_unit(&i.view())
}

fn fan_out(i: &Indexed) -> usize {
    callees(i)[0].len()
}

#[test]
fn callees_by_unit_julia() {
    // Distinct callables invoked, repeats counted once.
    assert_eq!(
        fan_out(&julia("function f(x)\n    a(x)\n    b(x)\n    a(x)\nend\n")),
        2
    );
    // A qualified call counts by its final name, so `Base.push!` is `push!`.
    let q = julia("function f(x)\n    g(x)\n    Base.push!(x, 1)\nend\n");
    assert_eq!(callees(&q)[0], BTreeSet::from(["g", "push!"]));
    // Recursion is not fan-out, and the signature's own call shape never counts.
    assert_eq!(
        fan_out(&julia(
            "function f(x)\n    return x <= 1 ? 1 : f(x - 1)\nend\n"
        )),
        0
    );
    assert_eq!(fan_out(&julia("function f()\n    return 1\nend\n")), 0);
    // A nested unit's calls belong to it.
    assert_eq!(
        fan_out(&julia(
            "function f(a)\n    helper(b) = g(h(b))\n    return helper(a)\nend\n"
        )),
        1
    );
}

#[test]
fn callees_by_unit_attributes_a_closures_calls_to_the_closure() {
    let i = julia(
        "function outer(x)\n    a = parse_header(x)\n    b = validate(a)\n    function inner()\n        return render(b)\n    end\n    return inner\nend\n",
    );
    let sets = callees(&i);
    assert_eq!(sets.len(), i.index.units().len());
    assert_eq!(sets[0], BTreeSet::from(["parse_header", "validate"]));
    assert_eq!(sets[1], BTreeSet::from(["render"]));
}

#[test]
fn callees_by_unit_python() {
    assert_eq!(
        fan_out(&python("def f(x):\n    a(x)\n    obj.b(x)\n    a(x)\n")),
        2
    );
    // The method name is the callee; the receiver is not part of the fan.
    assert_eq!(
        fan_out(&python("def f(x, y):\n    x.push(1)\n    y.push(2)\n")),
        1
    );
}

/// The union-find root of `x`.
fn find(root: &[usize], mut x: usize) -> usize {
    while root[x] != x {
        x = root[x];
    }
    x
}
