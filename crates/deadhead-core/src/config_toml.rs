//! A resolved [`Config`] written back out as a `.deadhead.toml`, so `deadhead config show`
//! prints what a scan will use in the form a project edits.

use std::path::Path;

use toml::{Table, Value};

use crate::config::{BandPair, Config, RELATIONAL_BANDS};
use crate::patterns::{PatternKind, PatternSpec};
use crate::report::Band;
use crate::rules::{BUILTIN_RULES, OPTIONAL_RULES, Rule, RuleKind, UnitScope};
use crate::scripts::{ScriptSpec, ScriptStage};

impl Config {
    /// This config as `.deadhead.toml` text that reads back as the same config. Every scalar
    /// rule's band and every per-unit rule's on/off state is written as in effect, defaults
    /// included, so the output answers what a scan will use; corpus-pass toggles, pattern
    /// bands and `[bands.<language>]` tables appear only where the config sets them. Paths are
    /// absolute.
    pub fn to_toml(&self) -> String {
        let mut out = Table::new();
        out.insert("cut".into(), Value::Float(self.cut()));
        out.insert("bands".into(), Value::Table(self.band_table()));
        out.insert("rules".into(), Value::Table(self.rule_table()));
        out.insert("clones".into(), Value::Table(self.clone_table()));
        out.insert(
            "reimplementation".into(),
            Value::Table(Table::from_iter([(
                "threshold".to_owned(),
                Value::Float(self.reimpl_threshold()),
            )])),
        );
        out.insert(
            "unreferenced".into(),
            Value::Table(Table::from_iter([(
                "roots".to_owned(),
                strings(self.unreferenced_roots()),
            )])),
        );
        let floor = self.cohesion_floor();
        out.insert(
            "low_cohesion".into(),
            Value::Table(Table::from_iter([
                ("min_units".to_owned(), integer(floor.min_units)),
                ("min_lines".to_owned(), integer(floor.min_lines)),
            ])),
        );
        self.insert_walk_settings(&mut out);
        out.insert("languages".into(), Value::Table(self.language_table()));
        out.insert("libraries".into(), Value::Table(self.library_table()));
        out.insert(
            "patterns".into(),
            Value::Table(self.patterns().iter().map(pattern_entry).collect()),
        );
        out.insert(
            "scripts".into(),
            Value::Table(self.scripts().iter().map(script_entry).collect()),
        );
        out.to_string()
    }

    /// What the walk reads: the ignore and test patterns, the source limits and the pattern
    /// directory.
    fn insert_walk_settings(&self, out: &mut Table) {
        out.insert("ignore".into(), strings(self.ignore()));
        out.insert("tests".into(), strings(self.tests()));
        let limits = self.source_limits();
        out.insert(
            "scan_generated".into(),
            Value::Boolean(limits.scan_generated),
        );
        out.insert("scan_vendored".into(), Value::Boolean(limits.scan_vendored));
        out.insert(
            "scan_gitignored".into(),
            Value::Boolean(limits.scan_gitignored),
        );
        out.insert(
            "max_file_bytes".into(),
            Value::Integer(i64::try_from(limits.max_file_bytes).unwrap_or(i64::MAX)),
        );
        if let Some(dir) = self.patterns_dir() {
            out.insert("patterns_dir".into(), path(dir));
        }
    }

    fn band_table(&self) -> Table {
        let mut bands = Table::new();
        for rule in BUILTIN_RULES.iter().chain(&OPTIONAL_RULES) {
            if let RuleKind::Scalar { band } = rule.kind() {
                let band = self.bands().get(rule.name()).copied().unwrap_or(band);
                bands.insert(rule.name().to_owned(), band_value(band));
            }
        }
        for (name, &band) in self.bands() {
            bands.insert(name.clone(), band_value(band));
        }
        for name in RELATIONAL_BANDS {
            if let Some(band) = self.relational().get(name) {
                bands.insert(name.to_owned(), band_value(band));
            }
        }
        for (language, set) in self.language_bands().tables() {
            let table = set.iter().map(|(n, &b)| (n.clone(), band_value(b)));
            bands.insert(language.clone(), Value::Table(table.collect()));
        }
        bands
    }

    fn rule_table(&self) -> Table {
        let mut rules: Table = self
            .rules()
            .iter()
            .map(|(name, &on)| (name.clone(), Value::Boolean(on)))
            .collect();
        for (set, default_on) in [(&BUILTIN_RULES[..], true), (&OPTIONAL_RULES[..], false)] {
            for rule in set {
                let on = self.rule_enabled(rule.name(), default_on);
                rules.insert(rule.name().to_owned(), Value::Boolean(on));
            }
        }
        for script in self.scripts() {
            if script.stage == ScriptStage::Predicate {
                continue;
            }
            let on = self.rule_enabled(&script.name, true);
            rules.insert(script.name.clone(), Value::Boolean(on));
        }
        rules
    }

    fn clone_table(&self) -> Table {
        let c = self.clones();
        Table::from_iter([
            ("min_size".to_owned(), integer(c.min_size)),
            ("threshold".to_owned(), Value::Float(c.threshold)),
            ("radius_factor".to_owned(), Value::Float(c.radius_factor)),
            (
                "library_threshold".to_owned(),
                Value::Float(c.library_threshold),
            ),
            (
                "library_gate_coverage".to_owned(),
                integer(c.library_gate_coverage),
            ),
            (
                "library_anchor_grain".to_owned(),
                Value::Boolean(c.library_anchor_grain),
            ),
        ])
    }

    fn language_table(&self) -> Table {
        self.languages()
            .values()
            .map(|spec| {
                let entry = Table::from_iter([
                    ("grammar".to_owned(), Value::from(spec.grammar.clone())),
                    ("queries".to_owned(), path(&spec.queries)),
                    ("extensions".to_owned(), strings(&spec.extensions)),
                ]);
                (spec.name.clone(), Value::Table(entry))
            })
            .collect()
    }

    fn library_table(&self) -> Table {
        self.libraries()
            .iter()
            .map(|lib| {
                let roots = lib.roots().iter().map(|r| path(r)).collect();
                let entry = Table::from_iter([
                    ("paths".to_owned(), Value::Array(roots)),
                    ("ignore".to_owned(), strings(lib.ignore())),
                ]);
                (lib.name().to_owned(), Value::Table(entry))
            })
            .collect()
    }
}

fn pattern_entry(spec: &PatternSpec) -> (String, Value) {
    let mut entry = Table::from_iter([
        ("message".to_owned(), Value::from(spec.message.clone())),
        ("severity".to_owned(), severity_value(spec.severity)),
        ("guard".to_owned(), Value::Boolean(spec.guard)),
        ("scope".to_owned(), scope_value(spec.scope)),
    ]);
    match spec.kind {
        PatternKind::Flag => {
            entry.insert("kind".into(), Value::from("flag"));
        }
        PatternKind::Scalar { band } => insert_kind(&mut entry, "scalar", "band", band_value(band)),
    }
    (spec.name.clone(), Value::Table(entry))
}

fn script_entry(spec: &ScriptSpec) -> (String, Value) {
    let mut entry = Table::from_iter([("script".to_owned(), path(&spec.path))]);
    if let Some(description) = &spec.description {
        entry.insert("description".into(), Value::from(description.clone()));
    }
    match spec.stage {
        ScriptStage::File => entry.insert("scope".into(), scope_value(spec.scope)),
        ScriptStage::Corpus => entry.insert("stage".into(), Value::from("corpus")),
        ScriptStage::Predicate => {
            entry.insert("stage".into(), Value::from("predicate"));
            return (spec.name.clone(), Value::Table(entry));
        }
    };
    match spec.kind {
        RuleKind::Flag { severity } => {
            insert_kind(&mut entry, "flag", "severity", severity_value(severity));
        }
        RuleKind::Scalar { band } => insert_kind(&mut entry, "scalar", "band", band_value(band)),
    }
    (spec.name.clone(), Value::Table(entry))
}

/// A rule's `kind` with the key that kind carries: a flag's severity, a scalar's band.
fn insert_kind(entry: &mut Table, kind: &str, key: &str, value: Value) {
    entry.insert("kind".into(), Value::from(kind));
    entry.insert(key.into(), value);
}

fn severity_value(severity: Band) -> Value {
    Value::from(if severity == Band::High {
        "high"
    } else {
        "warn"
    })
}

fn scope_value(scope: UnitScope) -> Value {
    Value::from(match scope {
        UnitScope::Any => "any",
        UnitScope::Callable => "callable",
    })
}

fn band_value((warn, high): BandPair) -> Value {
    Value::Array(vec![integer(warn), integer(high)])
}

/// A count as a TOML integer. Every count a config holds is far below `i64::MAX`.
fn integer(n: usize) -> Value {
    Value::Integer(i64::try_from(n).unwrap_or(i64::MAX))
}

fn strings(items: &[String]) -> Value {
    Value::Array(items.iter().cloned().map(Value::String).collect())
}

fn path(p: &Path) -> Value {
    Value::String(p.to_string_lossy().into_owned())
}
