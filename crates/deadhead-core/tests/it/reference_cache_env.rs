//! Where the default reference cache lives. Its own test binary with one test, since it
//! sets a process-wide environment variable. It only computes paths and never writes.

use std::path::PathBuf;

use deadhead_core::ReferenceCache;

#[test]
fn the_default_reference_cache_honours_deadhead_cache_dir_then_the_user_cache() {
    // SAFETY: the only test in this binary, so no other thread reads the environment.
    unsafe { std::env::set_var("DEADHEAD_CACHE_DIR", "/elsewhere/cache") };
    assert_eq!(
        ReferenceCache::Default.dir(),
        Some(PathBuf::from("/elsewhere/cache"))
    );
    // SAFETY: as above.
    unsafe { std::env::remove_var("DEADHEAD_CACHE_DIR") };
    let dir = ReferenceCache::Default.dir().unwrap();
    assert!(dir.ends_with("deadhead/references"), "{}", dir.display());
    let user = if cfg!(windows) {
        "LOCALAPPDATA"
    } else {
        "HOME"
    };
    let user = PathBuf::from(std::env::var_os(user).unwrap());
    assert!(dir.starts_with(user), "{}", dir.display());

    assert_eq!(
        ReferenceCache::At(PathBuf::from("/x")).dir(),
        Some(PathBuf::from("/x"))
    );
    assert_eq!(ReferenceCache::Off.dir(), None);
}
