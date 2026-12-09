//! Where the default digest cache lives. Its own test binary with one test, since it sets a
//! process-wide environment variable. It only computes paths and never writes.

use std::path::PathBuf;

use deadhead_core::{DigestCache, ReferenceCache};

#[test]
fn the_default_digest_cache_sits_beside_the_reference_cache() {
    // SAFETY: the only test in this binary, so no other thread reads the environment.
    unsafe { std::env::set_var("DEADHEAD_CACHE_DIR", "/elsewhere/cache") };
    assert_eq!(
        DigestCache::default_dir(),
        Some(PathBuf::from("/elsewhere/cache/digests"))
    );
    // SAFETY: as above.
    unsafe { std::env::remove_var("DEADHEAD_CACHE_DIR") };
    let dir = DigestCache::default_dir().unwrap();
    assert!(dir.ends_with("deadhead/digests"), "{}", dir.display());
    let references = ReferenceCache::Default.dir().unwrap();
    assert_eq!(dir.parent(), references.parent());
}
