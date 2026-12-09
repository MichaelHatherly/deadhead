//! `deadhead cache`, and the digest cache `check` and `graph` scan through.

use anyhow::{Context, Result};
use deadhead_core::{DigestCache, plural};

use crate::options::CacheCommand;
use crate::stdout;
use crate::timings;

/// The digest cache a scan reads and writes, `None` under `--no-cache` or with no cache
/// directory to put it in.
pub fn open(no_cache: bool) -> Option<DigestCache> {
    if no_cache {
        return None;
    }
    DigestCache::default_dir().map(DigestCache::new)
}

/// After a scan through `cache`: with `DEADHEAD_DEBUG` set, every entry it passed over on
/// stderr; publishing what the scan wrote and read; and, when it wrote entries, eviction down
/// to the size cap.
pub fn finish(cache: Option<&DigestCache>) {
    let Some(cache) = cache else { return };
    let debug = std::env::var_os("DEADHEAD_DEBUG").is_some_and(|v| !v.is_empty());
    let notes = cache.take_notes();
    if debug {
        for note in notes {
            eprintln!("debug: {note}");
        }
    }
    if let Err(e) = timings::phase("cache_publish", || cache.publish())
        && debug
    {
        eprintln!("debug: digest cache publish failed: {e}");
    }
    if cache.stats().wrote()
        && let Err(e) = timings::phase("cache_evict", || cache.evict())
        && debug
    {
        eprintln!("debug: digest cache eviction failed: {e}");
    }
}

pub fn run(command: &CacheCommand) -> Result<bool> {
    let dir = DigestCache::default_dir()
        .context("no user cache directory; set DEADHEAD_CACHE_DIR to name one")?;
    let cache = DigestCache::new(dir);
    let shown = cache.dir().display();
    match command {
        CacheCommand::Info => {
            let info = cache.info()?;
            stdout::print(&format!(
                "{shown}\n{} entries, {} of {}\n{}, {}, {}\n",
                info.entries,
                mib(info.bytes),
                mib(cache.max_bytes()),
                plural(info.entries - info.pairs - info.screens, "file digest"),
                plural(info.pairs, "near-clone pair set"),
                plural(info.screens, "generated-marker verdict")
            ))?;
        }
        CacheCommand::Clear => {
            let removed = cache.clear()?;
            stdout::print(&format!(
                "removed {} entries, {}, from {shown}\n",
                removed.entries,
                mib(removed.bytes)
            ))?;
        }
    }
    Ok(true)
}

#[allow(clippy::cast_precision_loss)]
fn mib(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / f64::from(1 << 20))
}
