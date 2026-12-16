//! The fixture corpus copied into a temporary root, shared by the engine and cache tests.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use deadhead_core::{
    Analysis, AnalyzeRequest, ConfigChoice, ConfigSources, GrammarSource, ReferenceCache,
    ScriptHost, analyze,
};
use deadhead_grammars::Registry;
use deadhead_lua::{LuaHost, Trust, TrustStore};
use tempfile::TempDir;

const CORPUS: &str = "../deadhead-grammars/tests/fixtures/corpus";

/// The languages [`World::new`] copies: two grammars hold every edit the tests make, and
/// each grammar a scan meets costs a query compile.
const LANGUAGES: [&str; 2] = ["julia", "python"];

/// A copy of the grammar fixture corpus, with clones and near misses, under `root/src`, with
/// the repo config read from `root`.
pub struct World {
    tmp: TempDir,
}

impl World {
    /// The Julia and Python fixtures alone.
    pub fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        for lang in LANGUAGES {
            copy_dir(
                &Path::new(CORPUS).join(lang),
                &tmp.path().join("src").join(lang),
            );
        }
        Self { tmp }
    }

    /// Every language's fixtures, seventeen grammars.
    pub fn full() -> Self {
        let tmp = TempDir::new().unwrap();
        copy_dir(Path::new(CORPUS), &tmp.path().join("src"));
        Self { tmp }
    }

    pub fn root(&self) -> &Path {
        self.tmp.path()
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        self.root().join("src").join(rel)
    }

    /// A request over the world's sources. With no `scripts` it runs the flags bundled with
    /// deadhead and declines every script the config declares.
    pub fn request<'a>(&self, scripts: Option<&'a dyn ScriptHost>) -> AnalyzeRequest<'a> {
        AnalyzeRequest {
            config: ConfigChoice::Discover(ConfigSources {
                global: None,
                toplevel: Some(self.root().to_owned()),
                explicit: None,
            }),
            reference_cache: ReferenceCache::Off,
            scripts: scripts.or(Some(LuaHost::builtin())),
            ..AnalyzeRequest::new(vec![self.root().join("src")])
        }
    }

    pub fn cold(&self, scripts: Option<&dyn ScriptHost>) -> Analysis {
        analyze(&self.request(scripts), &Registry::new()).unwrap()
    }

    pub fn file_count(&self) -> usize {
        count_files(&self.root().join("src"))
    }
}

pub fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

pub fn count_files(dir: &Path) -> usize {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                count_files(&e.path())
            } else {
                usize::from(Registry::new().for_path(&e.path()).is_some())
            }
        })
        .sum()
}

pub fn assert_same(warm: &Analysis, cold: &Analysis) {
    assert_eq!(warm.findings, cold.findings);
    assert_eq!(warm.warnings, cold.warnings);
    assert_eq!(warm.skipped, cold.skipped);
}

pub fn append(path: &Path, text: &str) {
    let mut source = fs::read_to_string(path).unwrap();
    source.push_str(text);
    fs::write(path, source).unwrap();
}

/// Flags every comment holding a to-do marker.
pub const TODO_LUA: &str = r#"
local M = { layout = 3 }
function M.measure(t)
  local out = {}
  for n in t:nodes("comment") do
    if t:text(n):find("TODO") then out[#out + 1] = n end
  end
  return out
end
return M
"#;

/// A trust policy over a store in `world`, vouching for the repo's scripts when `trusted`.
pub fn trust(world: &World, trusted: bool) -> Trust {
    let path = world.root().join("trust.toml");
    let mut store = TrustStore::load(&path).unwrap();
    if trusted {
        let config = deadhead_core::discover_config(
            &[world.root().join("src")],
            &ConfigSources {
                global: None,
                toplevel: Some(world.root().to_owned()),
                explicit: None,
            },
        )
        .unwrap()
        .config;
        store.trust(config.scripts()).unwrap();
    }
    Trust::new(store, None)
}
