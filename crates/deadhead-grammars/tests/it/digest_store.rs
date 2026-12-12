//! A digest written to bytes and read back is the digest it was: every column, capture,
//! reading and directive, under whatever path the reader collected the file at.

use crate::support;

use std::path::Path;

use deadhead_core::{
    CompiledLanguage, FileDigest, GrammarSource, NodeId, ScanRules, StoredSource, builtin_rules,
    decode_digest, digest_file, encode_digest,
};
use deadhead_grammars::Registry;
use deadhead_lua::LuaHost;
use support::fixtures;

fn assert_same(digest: &FileDigest, back: &FileDigest, path: &Path) {
    assert_eq!(back.path(), path);
    assert_eq!(back.key(), digest.key());
    assert_eq!(back.source(), digest.source());
    let (a, b) = (digest.tree(), back.tree());
    assert_eq!(a.node_count(), b.node_count());
    for i in 0..a.node_count() {
        let n = NodeId::new(u32::try_from(i).unwrap());
        assert_eq!(a.kind(n), b.kind(n));
        assert_eq!(a.is_named(n), b.is_named(n));
        assert_eq!(a.parent(n), b.parent(n));
        assert_eq!(a.first_child(n), b.first_child(n));
        assert_eq!(a.next_sibling(n), b.next_sibling(n));
        assert_eq!(a.byte_range(n), b.byte_range(n));
        assert_eq!(a.start_point(n), b.start_point(n), "{}", path.display());
        assert_eq!(a.end_point(n), b.end_point(n), "{}", path.display());
    }
    assert_eq!(back.index(), digest.index());
    assert_eq!(back.linkage(), digest.linkage());
    assert_eq!(back.subtrees(), digest.subtrees());
    assert_eq!(back.measures(), digest.measures());
    assert_eq!(
        back.suppressions().directives,
        digest.suppressions().directives
    );
}

#[test]
fn every_fixture_digest_reads_back_unchanged() {
    let registry = Registry::new();
    let rules = builtin_rules(LuaHost::builtin()).unwrap();
    let moved = Path::new("elsewhere/moved");
    let mut files = 0;
    for profile in registry.profiles() {
        let language = CompiledLanguage::new(profile.clone()).unwrap();
        for path in fixtures(profile) {
            let bytes = std::fs::read(&path).unwrap();
            let digest = digest_file(
                &language,
                ScanRules {
                    config: 7,
                    ..ScanRules::measuring(&rules)
                },
                &path,
                &bytes,
            )
            .unwrap();
            let stored = encode_digest(&digest);
            let file = StoredSource {
                path: moved,
                source: &bytes,
                language: &language,
                key: digest.key().clone(),
            };
            let back =
                decode_digest(&stored, file).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert_same(&digest, &back, moved);
            files += 1;
        }
    }
    assert!(files > 90, "{files} fixtures");
}

// A directive warning names the file it sits in, so a digest read back under another path
// names that path.
#[test]
fn a_directive_warning_names_the_path_read_back_under() {
    let registry = Registry::new();
    let language = CompiledLanguage::new(registry.language("julia").unwrap().clone()).unwrap();
    let rules = builtin_rules(LuaHost::builtin()).unwrap();
    let source = b"# deadhead-ignore: no_such_metric\nf(x) = x\n";
    let digest = digest_file(
        &language,
        ScanRules::measuring(&rules),
        Path::new("a.jl"),
        source,
    )
    .unwrap();
    assert_eq!(digest.suppressions().warnings[0].file, "a.jl");
    let stored = encode_digest(&digest);
    let file = StoredSource {
        path: Path::new("b.jl"),
        source,
        language: &language,
        key: digest.key().clone(),
    };
    let back = decode_digest(&stored, file).unwrap();
    assert_eq!(back.suppressions().warnings.len(), 1);
    assert_eq!(back.suppressions().warnings[0].file, "b.jl");
    assert_eq!(
        back.suppressions().warnings[0].token,
        digest.suppressions().warnings[0].token
    );
}

#[test]
fn truncated_bytes_fail_to_decode() {
    let registry = Registry::new();
    let language = CompiledLanguage::new(registry.language("python").unwrap().clone()).unwrap();
    let source = b"def f(x):\n    if x:\n        return 1\n    return 2\n";
    let digest = digest_file(
        &language,
        ScanRules::measuring(&builtin_rules(LuaHost::builtin()).unwrap()),
        Path::new("a.py"),
        source,
    )
    .unwrap();
    let stored = encode_digest(&digest);
    for cut in [0, 1, stored.len() / 2, stored.len() - 1] {
        let file = StoredSource {
            path: Path::new("a.py"),
            source,
            language: &language,
            key: digest.key().clone(),
        };
        assert!(decode_digest(&stored[..cut], file).is_err());
    }
}
