//! Deterministic corpora for the near-miss tests: generated clone units and the parsed
//! Julia and Python fixtures.

use std::collections::BTreeMap;
use std::path::Path;

use super::near::{CloneUnit, sorted_prefix};
use super::{fold, name_hash};
use crate::digest::{CompiledLanguage, FileDigest, digest_file};
use crate::profile::LanguageProfile;
use crate::report::Location;

/// A xorshift generator, so the generated corpus is the same on every run.
pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % n as u64).unwrap()
    }
}

const TYPES: [&str; 7] = ["call", "if", "id", "lit", "op", "ret", "var"];

/// A generated clone unit, the `i`th, its node types read from each hash modulo seven.
pub(crate) fn unit(i: usize, sequence: Vec<u64>) -> CloneUnit<'static> {
    let mut counts: BTreeMap<&str, u32> = BTreeMap::new();
    for &h in &sequence {
        *counts
            .entry(TYPES[usize::try_from(h).unwrap() % TYPES.len()])
            .or_default() += 1;
    }
    CloneUnit {
        language: "gen",
        location: Location::new("gen", i + 1, "u"),
        suppressed: false,
        sorted: sorted_prefix(&sequence),
        digest: sequence
            .iter()
            .fold(name_hash("gen"), |acc, &h| fold(acc, h)),
        size: sequence.len(),
        histogram: counts.into_iter().collect(),
        sequence,
    }
}

/// Families of edited copies of random sequences over a small alphabet, so hashes repeat
/// within a unit and across the corpus. Lengths run from 6 to past [`LCS_CAP`], across
/// every band edge between, and copies near an edge land either side of it.
///
/// [`LCS_CAP`]: super::LCS_CAP
pub(crate) fn generated() -> Vec<CloneUnit<'static>> {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut units = Vec::new();
    for _ in 0..60 {
        let len = [
            6, 7, 8, 15, 16, 31, 33, 63, 64, 120, 255, 260, 399, 401, 520,
        ][rng.below(15)];
        let base: Vec<u64> = (0..len).map(|_| rng.below(24) as u64).collect();
        for _ in 0..=rng.below(5) {
            let mut copy = base.clone();
            for _ in 0..rng.below(1 + len / 8) {
                let at = rng.below(copy.len());
                match rng.below(3) {
                    0 => copy[at] = rng.below(24) as u64,
                    1 if copy.len() > 2 => {
                        copy.remove(at);
                    }
                    _ => copy.insert(at, rng.below(24) as u64),
                }
            }
            units.push(unit(units.len(), copy));
        }
    }
    units
}

/// The parsed corpus fixtures of `language`, in path order.
pub(crate) fn fixture_files(language: &'static str, extension: &'static str) -> Vec<FileDigest> {
    let grammar: tree_sitter::Language = match language {
        "julia" => tree_sitter_julia::LANGUAGE.into(),
        _ => tree_sitter_python::LANGUAGE.into(),
    };
    let queries = Path::new(env!("CARGO_MANIFEST_DIR")).join("../deadhead-grammars/queries");
    let read = |suffix: &str| fs_read(&queries.join(format!("{language}{suffix}")));
    let profile = LanguageProfile::new(language, &[extension], grammar, read(".scm"))
        .with_scopes(read(".scopes.scm"))
        .with_imports(read(".imports.scm"));
    let compiled = CompiledLanguage::new(profile).unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../deadhead-grammars/tests/fixtures/corpus")
        .join(language);
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    paths
        .iter()
        .map(|p| {
            let source = std::fs::read(p).unwrap();
            digest_file(&compiled, &[], &[], p, &source, 0).unwrap()
        })
        .collect()
}

fn fs_read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}
