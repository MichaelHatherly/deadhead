//! Every metric a scan can report reads back a description: a built-in from the table, a
//! pattern from its message, a script from its declared description.

use std::fs;

use deadhead_core::{
    BUILTIN_RULES, Config, METRIC_DOCS, OPTIONAL_RULES, RELATIONAL_METRICS, Rule, metric_doc,
    value_meaning,
};
use tempfile::TempDir;

#[test]
fn every_builtin_metric_has_exactly_one_description() {
    let mut names: Vec<&str> = BUILTIN_RULES
        .iter()
        .chain(&OPTIONAL_RULES)
        .map(Rule::name)
        .chain(RELATIONAL_METRICS)
        .collect();
    names.sort_unstable();
    let mut documented: Vec<&str> = METRIC_DOCS.iter().map(|(name, _)| *name).collect();
    documented.sort_unstable();
    assert_eq!(documented, names);
    let config = Config::default();
    for name in names {
        let text = metric_doc(&config, name).unwrap();
        assert!(text.ends_with('.'), "{name}: {text}");
    }
}

#[test]
fn a_declared_rule_reads_its_own_description() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("a.lua"), "return { layout = 3 }").unwrap();
    let toml = "[patterns.no_eval]\nmessage = \"Calls eval on a string.\"\n\
                [scripts.described]\nscript = \"a.lua\"\ndescription = \"Counts widgets.\"\n\
                [scripts.silent]\nscript = \"a.lua\"\n";
    let path = dir.path().join(".deadhead.toml");
    fs::write(&path, toml).unwrap();
    let loaded = Config::load(&[&path]).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let config = loaded.config;
    assert_eq!(
        metric_doc(&config, "no_eval").unwrap(),
        "Calls eval on a string."
    );
    assert_eq!(metric_doc(&config, "described").unwrap(), "Counts widgets.");
    let silent = metric_doc(&config, "silent").unwrap();
    assert!(
        silent.contains("a.lua") && silent.contains("no description"),
        "{silent}"
    );
    assert_eq!(metric_doc(&config, "no_such_metric"), None);
}

#[test]
fn a_description_edit_keeps_the_fingerprint() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("a.lua"), "return { layout = 3 }").unwrap();
    let path = dir.path().join(".deadhead.toml");
    let fingerprint = |description: &str| {
        let toml = format!("[scripts.r]\nscript = \"a.lua\"\ndescription = \"{description}\"\n");
        fs::write(&path, toml).unwrap();
        Config::load(&[&path]).unwrap().config.fingerprint()
    };
    assert_eq!(fingerprint("One."), fingerprint("Two."));
}

// Every description that says what its value is yields that clause, so explain can gloss
// a value no band reads.
#[test]
fn a_description_naming_its_value_yields_the_clause() {
    for (name, text) in METRIC_DOCS {
        if text.contains("value") {
            assert!(value_meaning(text).is_some(), "{name}: {text}");
        }
    }
    let doc = |name: &str| METRIC_DOCS.iter().find(|(n, _)| *n == name).unwrap().1;
    assert_eq!(
        value_meaning(doc("duplicate")),
        Some("is the number of copies")
    );
    assert_eq!(
        value_meaning(doc("library_duplicate")),
        Some("is the percentage of your function the library code covers")
    );
    assert_eq!(
        value_meaning(doc("reimplementation")),
        Some("is the share of that vocabulary the two hold in common, in percent")
    );
    assert_eq!(
        value_meaning(doc("distant_definition")),
        Some("counts the top-level definitions between them")
    );
    assert_eq!(value_meaning(doc("cyclomatic")), None);
}
