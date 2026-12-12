//! Trust on first use: a repository's scripts run only once `deadhead trust` has recorded
//! their hashes, and a user-global config's scripts always run. Every store here lives in a
//! temporary directory, never the user's config.

use std::fs;
use std::path::{Path, PathBuf};

use deadhead_core::{
    Analysis, AnalyzeRequest, AnalyzeWarning, Config, ConfigChoice, ConfigSources, analyze,
    discover_config,
};
use deadhead_grammars::Registry;
use deadhead_lua::{LuaHost, Trust, TrustStore, Verdict, trust_store_path_in};
use tempfile::TempDir;

/// Flags every comment holding a to-do marker.
const TODO_LUA: &str = r#"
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

const TODO_TOML: &str = "[scripts.todo_left]\nscript = \"lint/todo.lua\"\nseverity = \"high\"\n";

/// A repository root declaring `todo_left` in its `.deadhead.toml`, a user-global config
/// directory beside it, and one Julia file holding a to-do marker.
struct World {
    tmp: TempDir,
}

impl World {
    fn new(repo_toml: &str, global_toml: Option<&str>) -> Self {
        let world = Self {
            tmp: TempDir::new().unwrap(),
        };
        let repo = world.repo();
        fs::create_dir_all(repo.join("lint")).unwrap();
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::write(repo.join("lint/todo.lua"), TODO_LUA).unwrap();
        fs::write(repo.join(".deadhead.toml"), repo_toml).unwrap();
        fs::write(repo.join("src/a.jl"), "# TODO tidy\nf(x) = x\n").unwrap();
        if let Some(text) = global_toml {
            let global = world.global();
            fs::create_dir_all(global.parent().unwrap().join("lint")).unwrap();
            fs::write(global.parent().unwrap().join("lint/todo.lua"), TODO_LUA).unwrap();
            fs::write(global, text).unwrap();
        }
        world
    }

    fn repo(&self) -> PathBuf {
        self.tmp.path().join("repo")
    }

    fn global(&self) -> PathBuf {
        self.tmp.path().join("xdg/deadhead/config.toml")
    }

    fn store_path(&self) -> PathBuf {
        self.tmp.path().join("xdg/deadhead/trust.toml")
    }

    fn sources(&self) -> ConfigSources {
        ConfigSources {
            global: Some(self.global()),
            toplevel: Some(self.repo()),
            explicit: None,
        }
    }

    fn config(&self) -> Config {
        discover_config(&[self.repo()], &self.sources())
            .unwrap()
            .config
    }

    fn trust(&self) -> Trust {
        let store = TrustStore::load(&self.store_path()).unwrap();
        Trust::new(store, Some(self.global()))
    }

    /// Records every repository script the config declares, as `deadhead trust` does.
    fn trust_repo(&self) {
        let mut store = TrustStore::load(&self.store_path()).unwrap();
        let config = self.config();
        store.trust(config.scripts()).unwrap();
        store.save(&self.store_path()).unwrap();
    }

    fn scan(&self) -> Analysis {
        self.scan_with(self.trust())
    }

    fn scan_with(&self, trust: Trust) -> Analysis {
        let host = LuaHost::new(trust);
        let request = AnalyzeRequest {
            config: ConfigChoice::Discover(self.sources()),
            scripts: Some(&host),
            ..AnalyzeRequest {
                scripts: Some(LuaHost::builtin()),
                ..AnalyzeRequest::new(vec![self.repo().join("src")])
            }
        };
        analyze(&request, &Registry::new()).unwrap()
    }
}

fn todo_findings(analysis: &Analysis) -> usize {
    analysis
        .findings
        .iter()
        .filter(|f| f.metric == "todo_left")
        .count()
}

fn skipped_warnings(analysis: &Analysis) -> Vec<String> {
    analysis
        .warnings
        .iter()
        .filter(|w| matches!(w, AnalyzeWarning::SkippedScript(_)))
        .map(ToString::to_string)
        .collect()
}

fn assert_contains(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "{part:?} missing from {text}");
    }
}

// An untrusted repository script never runs: the scan warns, naming the command that would
// let it, and the findings list it as skipped rather than reading clean.
#[test]
fn the_engine_skips_an_untrusted_repo_script_and_warns() {
    let world = World::new(TODO_TOML, None);
    let analysis = world.scan();
    assert_eq!(todo_findings(&analysis), 0);
    let warned = skipped_warnings(&analysis);
    assert_eq!(warned.len(), 1, "{:?}", analysis.warnings);
    let root = dunce::canonicalize(world.repo()).unwrap();
    let command = format!("deadhead trust {}", root.display());
    assert_contains(
        &warned[0],
        &["`todo_left`", "lint/todo.lua", "not trusted", &command],
    );
    let skipped = analysis.findings.skipped_scripts();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].rule, "todo_left");
    assert_contains(&skipped[0].reason, &[&command]);
    assert!(!world.store_path().exists(), "a scan wrote the trust store");
}

// Trusting the repository runs its script; editing the script afterwards skips it again,
// with a warning that says it changed.
#[test]
fn a_trusted_script_runs_until_it_changes() {
    let world = World::new(TODO_TOML, None);
    world.trust_repo();
    let analysis = world.scan();
    assert_eq!(todo_findings(&analysis), 1);
    assert_eq!(skipped_warnings(&analysis), [] as [std::string::String; 0]);
    assert_eq!(analysis.findings.skipped_scripts(), []);

    fs::write(
        world.repo().join("lint/todo.lua"),
        TODO_LUA.replace("TODO", "FIXME"),
    )
    .unwrap();
    let analysis = world.scan();
    assert_eq!(todo_findings(&analysis), 0);
    let warned = skipped_warnings(&analysis);
    assert_eq!(warned.len(), 1, "{:?}", analysis.warnings);
    assert_contains(&warned[0], &["`todo_left`", "changed", "deadhead trust"]);

    world.trust_repo();
    assert_eq!(
        todo_findings(&world.scan()),
        0,
        "FIXME finds no TODO comment"
    );
    assert_eq!(
        skipped_warnings(&world.scan()),
        [] as [std::string::String; 0]
    );
}

const OPT_IN: &str = "trusted for this run by --trust-repo";

// A run that opts in runs a repository script nobody trusted, or one changed since, and says
// so in its warnings and findings; it records nothing, so the next run without the opt-in
// skips the script again.
#[test]
fn an_opt_in_runs_repo_scripts_for_one_run_without_recording_them() {
    let world = World::new(TODO_TOML, None);
    let opted = world.trust().with_opt_in(OPT_IN);
    let config = world.config();
    assert_eq!(
        opted.check(&config.scripts()[0]),
        Verdict::OptedIn(OPT_IN.to_owned())
    );
    let analysis = world.scan_with(opted);
    assert_eq!(todo_findings(&analysis), 1);
    assert_eq!(analysis.findings.skipped_scripts(), []);
    let listed = analysis.findings.opted_in_scripts();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].rule, "todo_left");
    assert_eq!(listed[0].reason, OPT_IN);
    assert!(analysis.warnings.iter().any(|w| matches!(
        w,
        AnalyzeWarning::OptedInScript(s) if s.rule == "todo_left"
    )));
    assert!(
        !world.store_path().exists(),
        "an opt-in wrote the trust store"
    );
    assert_eq!(todo_findings(&world.scan()), 0);

    world.trust_repo();
    fs::write(
        world.repo().join("lint/todo.lua"),
        format!("{TODO_LUA}\n-- edited\n"),
    )
    .unwrap();
    let changed = world.scan_with(world.trust().with_opt_in(OPT_IN));
    assert_eq!(todo_findings(&changed), 1);
    assert_eq!(changed.findings.opted_in_scripts().len(), 1);
}

// A script the store already trusts, or a user-global one, runs as it would without the
// opt-in and is not listed as run under it.
#[test]
fn an_opt_in_leaves_trusted_scripts_as_they_were() {
    let world = World::new(TODO_TOML, None);
    world.trust_repo();
    let trusted = world.scan_with(world.trust().with_opt_in(OPT_IN));
    assert_eq!(todo_findings(&trusted), 1);
    assert_eq!(trusted.findings.opted_in_scripts(), []);
    let global = World::new("", Some(TODO_TOML));
    let analysis = global.scan_with(global.trust().with_opt_in(OPT_IN));
    assert_eq!(analysis.findings.opted_in_scripts(), []);
    assert!(analysis.warnings.is_empty(), "{:?}", analysis.warnings);
}

// A user-global config is the user's own, so its scripts run with nothing trusted.
#[test]
fn a_user_global_script_always_runs() {
    let world = World::new("", Some(TODO_TOML));
    let analysis = world.scan();
    assert_eq!(todo_findings(&analysis), 1);
    assert!(analysis.warnings.is_empty(), "{:?}", analysis.warnings);
}

// Trusting records each script under the directory of the config declaring it, with its path
// relative to that root, and leaves other roots alone; untrusting a root drops its entry.
#[test]
fn the_store_round_trips_and_replaces_a_roots_entries() {
    let world = World::new(TODO_TOML, None);
    world.trust_repo();
    let mut store = TrustStore::load(&world.store_path()).unwrap();
    let root = dunce::canonicalize(world.repo()).unwrap();
    let entries: Vec<_> = store
        .roots()
        .map(|(r, scripts)| (r.to_owned(), scripts.keys().cloned().collect::<Vec<_>>()))
        .collect();
    assert_eq!(entries, [(root.clone(), vec!["lint/todo.lua".to_owned()])]);

    let other = World::new(TODO_TOML, None);
    let recorded = store.trust(other.config().scripts()).unwrap();
    assert_eq!(recorded, [dunce::canonicalize(other.repo()).unwrap()]);
    assert_eq!(store.roots().count(), 2);
    assert!(store.untrust(&root));
    assert!(!store.untrust(&root));
    store.save(&world.store_path()).unwrap();
    let back = TrustStore::load(&world.store_path()).unwrap();
    assert_eq!(back.roots().count(), 1);
    assert_eq!(skipped_warnings(&world.scan()).len(), 1);
}

// A missing store reads as empty, and a store that does not parse is an error naming the
// file rather than a silent empty store.
#[test]
fn a_missing_store_is_empty_and_a_broken_one_is_an_error() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("none/trust.toml");
    assert_eq!(TrustStore::load(&path).unwrap().roots().count(), 0);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "not = [toml").unwrap();
    let err = TrustStore::load(&path).unwrap_err().to_string();
    assert_contains(&err, &["none/trust.toml"]);
}

// The store lives beside the user-global config unless an override names another file.
#[test]
fn the_store_path_follows_the_override_then_the_config_home() {
    let home = Path::new("/home/u");
    assert_eq!(
        trust_store_path_in(Some("/t/store.toml".as_ref()), None, Some(home)),
        Some(PathBuf::from("/t/store.toml"))
    );
    assert_eq!(
        trust_store_path_in(Some("".as_ref()), Some("/x".as_ref()), Some(home)),
        Some(PathBuf::from("/x/deadhead/trust.toml"))
    );
    assert_eq!(
        trust_store_path_in(None, None, Some(home)),
        Some(PathBuf::from("/home/u/.config/deadhead/trust.toml"))
    );
    assert_eq!(trust_store_path_in(None, None, None), None);
}
