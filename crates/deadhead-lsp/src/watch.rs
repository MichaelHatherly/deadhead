//! The server's own file watcher. Each event that could change a scan, a file a grammar
//! parses or one a config, pattern query, script or trust store could live in, is passed on
//! as its paths; the debounce in the main loop decides when they are analysed.

use std::path::{Component, Path, PathBuf};

use crossbeam_channel::Sender;
use deadhead_core::GrammarSource;
use deadhead_grammars::Registry;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

/// Watches each root recursively, and the directory of each of `files` (the trust store and
/// the user-global config) on its own when no root holds it.
pub fn start(
    roots: &[PathBuf],
    files: &[PathBuf],
    tx: Sender<Vec<PathBuf>>,
) -> notify::Result<RecommendedWatcher> {
    let registry = Registry::new();
    let extra = files.to_vec();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
        let Ok(event) = event else { return };
        if event.kind.is_access() {
            return;
        }
        let paths: Vec<PathBuf> = event
            .paths
            .into_iter()
            .filter(|p| extra.contains(p) || relevant(p, &registry))
            .collect();
        if !paths.is_empty() {
            let _ = tx.send(paths);
        }
    })?;
    for root in roots {
        watcher.watch(root, RecursiveMode::Recursive)?;
    }
    // Watching a path again replaces its mode, so a directory under a root is left to the
    // root's recursive watch.
    for file in files {
        if let Some(dir) = file.parent().filter(|d| d.is_dir())
            && !roots.iter().any(|r| dir.starts_with(r))
        {
            watcher.watch(dir, RecursiveMode::NonRecursive)?;
        }
    }
    Ok(watcher)
}

/// Whether a change at `path` could change a scan: nothing under `.git`; a file a grammar
/// parses, a config, query or script file, or a path with no extension, which may be a
/// directory moved or removed whole.
fn relevant(path: &Path, registry: &Registry) -> bool {
    if path
        .components()
        .any(|c| c == Component::Normal(".git".as_ref()))
    {
        return false;
    }
    let ext = path.extension().and_then(|e| e.to_str());
    matches!(ext, None | Some("toml" | "scm" | "lua")) || registry.for_path(path).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_paths_a_scan_could_read_are_relevant() {
        let registry = Registry::new();
        for path in [
            "/w/src/a.jl",
            "/w/.deadhead.toml",
            "/w/.deadhead/patterns/julia.patterns.scm",
            "/w/lint/todo.lua",
            "/w/src/gone",
        ] {
            assert!(relevant(Path::new(path), &registry), "{path}");
        }
        for path in [
            "/w/.git/index",
            "/w/.git/objects/ab",
            "/w/notes.txt",
            "/w/build.log",
        ] {
            assert!(!relevant(Path::new(path), &registry), "{path}");
        }
    }
}
