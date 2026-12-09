//! What each metric reads and what its value means, a sentence or two per name: the text a
//! frontend shows beside a finding. A project's own rules describe themselves, a pattern by
//! its `message` and a script by its declared `description`.

use crate::config::Config;

/// Every built-in, optional and relational metric with its description.
pub static METRIC_DOCS: [(&str, &str); 39] = [
    (
        "cyclomatic",
        "Decision points in a unit plus one: each branch, loop and short-circuit operator \
         adds a path to test. Split the unit or flatten its conditionals.",
    ),
    (
        "cognitive_complexity",
        "Decision points weighted by the nesting they sit under, so a branch three levels \
         deep costs more than one at the top. Extract the nested logic or return early.",
    ),
    (
        "function_length",
        "Lines in a definition, from its signature to its last line. Top-level code is not \
         measured.",
    ),
    (
        "nesting_depth",
        "The deepest nesting of blocks inside a unit. Guard clauses and extracted helpers \
         bring it down.",
    ),
    (
        "parameter_count",
        "Parameters in a definition's signature. Many parameters often travel together and \
         belong in one structure.",
    ),
    (
        "boolean_complexity",
        "The most short-circuit operators (`&&`, `||`, `??`) joined into one expression in \
         a unit. Name the parts as variables or a predicate function.",
    ),
    (
        "identical_operands",
        "An operator applied to two identical operands, such as `x == x` or `a && a`, which \
         is almost always a typo for a different name.",
    ),
    (
        "duplicate_branches",
        "A conditional whose branches are all identical, so the condition decides nothing.",
    ),
    (
        "empty_body",
        "A definition whose body does nothing. Fill it in, delete it, or say why it is \
         empty in a comment.",
    ),
    (
        "empty_catch",
        "A catch clause that discards the error it caught, so a failure passes silently.",
    ),
    (
        "stub_marker",
        "A `TODO`/`FIXME`/`XXX`/`HACK` comment: work the author marked as unfinished.",
    ),
    (
        "return_in_finally",
        "A `return` inside a finally clause, which discards any error or earlier return in \
         flight.",
    ),
    (
        "unused_parameter",
        "A parameter that nothing in its unit references.",
    ),
    (
        "unused_local",
        "A local binding that nothing in its unit references.",
    ),
    (
        "broad_catch",
        "A catch-all handler, which also catches interrupts and exits. Catch the narrower \
         error type the code expects.",
    ),
    (
        "return_count",
        "Return points in a definition. Many exits make the result hard to trace.",
    ),
    (
        "trivial_wrapper",
        "A definition whose body is one delegating call, a layer that adds a name and \
         nothing else.",
    ),
    (
        "unreachable_after_jump",
        "Code after an unconditional `return`, `break`, `continue` or `throw` in the same \
         block, or after a call that never returns such as Rust's `panic!`, which never runs.",
    ),
    (
        "npath",
        "Acyclic execution paths through a unit, which multiply with each sequential branch \
         where cyclomatic complexity adds.",
    ),
    (
        "local_count",
        "Distinct local names a definition binds, a proxy for how much state a reader holds \
         at once.",
    ),
    (
        "shadowed_variable",
        "A local binding that hides one of the same name in an enclosing scope.",
    ),
    (
        "fan_out",
        "Distinct callables a unit invokes, read by name. High fan-out marks an orchestrator \
         or a unit doing several jobs.",
    ),
    (
        "duplicate",
        "Code copied exactly, a whole function or a block, at every listed site. The value \
         is the number of copies. Extract the shared code once and call it from each site.",
    ),
    (
        "near_duplicate",
        "Code copied with small edits at every listed site, matched by tree shape. The value \
         is the weakest pairwise similarity in the cluster, in percent. Extract the shared \
         part and pass what differs as parameters.",
    ),
    (
        "library_duplicate",
        "A function whose code a configured library already provides. The value is \
         the percentage of your function the library code covers, and the label names the \
         library function. A high band means a public whole function matched: call it \
         instead.",
    ),
    (
        "library_near_duplicate",
        "A function that repeats library code with edits, matched by tree shape. The value \
         is the coverage of your function, in percent. It only proposes a match and never \
         reaches the error floor.",
    ),
    (
        "unnatural",
        "Code that is surprising against the rest of the corpus: the cross-entropy of a \
         unit's tokens under an n-gram model of the corpus, in hundredths of a bit per \
         token. Unusual code is not wrong, but it is where a reviewer slows down.",
    ),
    (
        "low_cohesion",
        "A file holding several independent groups of definitions that never reference each \
         other. The value is the number of groups; each could be its own file.",
    ),
    (
        "scattered",
        "A file whose units each belong with a different other module. The value counts the \
         modules anchored elsewhere that its units are pulled toward.",
    ),
    (
        "split_audience",
        "A file whose definitions serve separate groups of consumers that share nothing. The \
         value is the number of groups; splitting the file along them shrinks every \
         consumer's dependency.",
    ),
    (
        "misplaced",
        "A unit whose references land mostly in one other file. The label names that file as \
         its suggested home, and the value is the share of its coupling there, in percent.",
    ),
    (
        "distant_definition",
        "A definition far from its nearest use in the same file. The value counts the \
         top-level definitions between them.",
    ),
    (
        "unreferenced",
        "A private definition that nothing reachable from the public surface references, \
         matched by name. It is likely dead code.",
    ),
    (
        "reimplementation",
        "Two units with the same rare vocabulary in different shapes, so one may rewrite the \
         other. The vocabulary is callee names and identifier words, and the value is the \
         share of that vocabulary the two hold in common, in percent. It is a proposal, off by default.",
    ),
    (
        "back_edge",
        "References from one directory back into another when nearly all references between \
         the two run the other way, against the layering the code established. The value is \
         the majority direction's share, in percent; the locations are the import and each \
         reference to move.",
    ),
    (
        "dependency_cycle",
        "Files that depend on each other in a cycle through their references. The value is \
         the number of files in the cyclic group; break the cycle at its weakest edge.",
    ),
    (
        "hub",
        "A file that much of the corpus depends on and that depends on much of it, so a \
         change propagates both ways. The value is the smaller of its distinct fan-in and \
         fan-out files.",
    ),
    (
        "incoherent_package",
        "A directory whose contents mostly belong to communities anchored in other \
         directories. The value is the share anchored elsewhere, in percent.",
    ),
    (
        "divisible_package",
        "A directory whose children fall into independent groups that never became \
         subdirectories. The value is how self-contained the best group is, in percent; the \
         label proposes the folders.",
    ),
];

/// The clause of a metric `description` saying what its value is, from the verb after
/// "value" to the end of that clause: `is the number of copies` for `duplicate`. `None`
/// when the description never names its value.
pub fn value_meaning(description: &str) -> Option<&str> {
    let start = ["value is ", "value counts "]
        .iter()
        .find_map(|lead| description.find(lead))?
        + "value ".len();
    let clause = &description[start..];
    let end = [". ", "; ", ", and "]
        .iter()
        .filter_map(|stop| clause.find(stop))
        .min()
        .unwrap_or_else(|| clause.trim_end_matches('.').len());
    Some(&clause[..end])
}

/// What `metric` reads, for `config`'s rules: a built-in's description, a pattern's
/// message, or a script's declared description. A script that declares none is described
/// by its path. `None` for a name nothing declares.
pub fn metric_doc(config: &Config, metric: &str) -> Option<String> {
    if let Some((_, text)) = METRIC_DOCS.iter().find(|(name, _)| *name == metric) {
        return Some((*text).to_owned());
    }
    if let Some(pattern) = config.patterns().iter().find(|p| p.name == metric) {
        return Some(pattern.message.clone());
    }
    let script = config.scripts().iter().find(|s| s.name == metric)?;
    Some(script.description.clone().unwrap_or_else(|| {
        format!(
            "A scripted rule from {}, whose declaration gives no description.",
            script.path.display()
        )
    }))
}
