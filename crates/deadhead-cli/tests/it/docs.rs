//! The book under `docs/book/src` checked against the binary it documents: every relative
//! link resolves, every page is in `SUMMARY.md`, and every command a `console` block shows
//! runs. The metric reference agrees with the rules and descriptions in `deadhead-core`, and
//! the configuration page with the defaults `deadhead config show` prints.
//!
//! A page's fenced blocks run top to bottom in a fresh copy of `docs/book/fixture`, committed
//! as a git repository with `origin/main` pointing at that commit. In a `console` block each
//! `$ ` line is a command, run by `sh` with the built `deadhead` first on `PATH`; the other
//! lines are its output and are not compared. A command must exit 0, or the status a
//! `status=N` attribute on the block names (```` ```console,status=1 ````), and must not
//! warn about an unknown config key or directive name. In a block with the `excerpt`
//! attribute the output lines a command shows must appear in its stdout, in order, so an
//! example finding stays what the binary prints. `$ cd <dir>` moves the page's working
//! directory. A block with a `file=<path>` attribute writes its text to that path, relative
//! to the working directory, before the next block runs. Pages run four at a time. A
//! `deadhead check` or `deadhead graph` repeated in one directory reuses its earlier output when
//! only such reads ran in between, since nothing changed that could move it.

#[cfg(unix)]
use std::collections::HashMap;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::sync::atomic::{AtomicUsize, Ordering};

use deadhead_core::{
    BUILTIN_RULES, ConceptName, Config, GrammarSource, METRIC_DOCS, OPTIONAL_RULES,
    PredicateRegistry, Rule, RuleKind, TOGGLEABLE_RELATIONAL, compile_pattern_query, linkage,
};
use deadhead_grammars::Registry;
use tempfile::TempDir;

fn book_src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/book/src")
}

/// Every Markdown page under the book source, `SUMMARY.md` included, sorted.
fn pages() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "md") {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&book_src(), &mut out);
    out.sort();
    out
}

fn rel(path: &Path) -> String {
    path.strip_prefix(book_src())
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

struct Block {
    lang: String,
    attrs: Vec<String>,
    text: String,
}

impl Block {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find_map(|a| a.strip_prefix(name)?.strip_prefix('='))
    }
}

/// The page's fenced blocks in order, and its prose with every block removed.
fn split(text: &str) -> (Vec<Block>, String) {
    let mut blocks = Vec::new();
    let mut prose = String::new();
    let mut open: Option<(String, Block)> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some((fence, block)) = &mut open {
            if trimmed.starts_with(fence.as_str()) && trimmed.trim_matches('`').is_empty() {
                blocks.push(open.take().unwrap().1);
            } else {
                block.text.push_str(line);
                block.text.push('\n');
            }
            continue;
        }
        if trimmed.starts_with("```") {
            let ticks = trimmed.len() - trimmed.trim_start_matches('`').len();
            let mut info = trimmed[ticks..].split(',').map(|s| s.trim().to_owned());
            let lang = info.next().unwrap_or_default();
            let block = Block {
                lang,
                attrs: info.collect(),
                text: String::new(),
            };
            open = Some(("`".repeat(ticks), block));
        } else {
            prose.push_str(line);
            prose.push('\n');
        }
    }
    assert!(open.is_none(), "unclosed code fence");
    (blocks, prose)
}

/// mdBook's anchor for a heading: lowercase, spaces to `-`, only alphanumerics, `-` and `_`.
fn slug(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

fn anchors(prose: &str) -> BTreeSet<String> {
    prose
        .lines()
        .filter_map(|l| l.strip_prefix('#'))
        .map(|l| slug(l.trim_start_matches('#')))
        .collect()
}

/// The target of every inline link `[text](target)` in `prose`, inline code skipped.
fn link_targets(prose: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in prose.lines() {
        let mut in_code = false;
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'`' => in_code = !in_code,
                b']' if !in_code && bytes.get(i + 1) == Some(&b'(') => {
                    if let Some(end) = line[i + 2..].find(')') {
                        out.push(line[i + 2..i + 2 + end].to_owned());
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
    out
}

#[test]
fn book_links_resolve() {
    let mut broken = Vec::new();
    let mut listed = BTreeSet::new();
    for page in pages() {
        let (_, prose) = split(&fs::read_to_string(&page).unwrap());
        let is_summary = page.ends_with("SUMMARY.md");
        for target in link_targets(&prose) {
            if target.contains("://") || target.starts_with("mailto:") {
                continue;
            }
            if target.is_empty() {
                assert!(is_summary, "{}: empty link outside SUMMARY.md", rel(&page));
                continue;
            }
            let (file, anchor) = target.split_once('#').unwrap_or((&target, ""));
            let resolved = if file.is_empty() {
                page.clone()
            } else {
                page.parent().unwrap().join(file)
            };
            if is_summary {
                listed.insert(dunce::canonicalize(&resolved).unwrap_or(resolved.clone()));
            }
            let Ok(text) = fs::read_to_string(&resolved) else {
                broken.push(format!("{}: {target} (no such page)", rel(&page)));
                continue;
            };
            if !anchor.is_empty() && !anchors(&split(&text).1).contains(anchor) {
                broken.push(format!("{}: {target} (no such heading)", rel(&page)));
            }
        }
    }
    for page in pages() {
        if !page.ends_with("SUMMARY.md") && !listed.contains(&dunce::canonicalize(&page).unwrap()) {
            broken.push(format!("{}: not listed in SUMMARY.md", rel(&page)));
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

#[test]
fn book_shell_blocks_hold_no_deadhead_command() {
    for page in pages() {
        let (blocks, _) = split(&fs::read_to_string(&page).unwrap());
        for block in blocks {
            if ["sh", "bash", "shell"].contains(&block.lang.as_str()) {
                assert!(
                    !block
                        .text
                        .lines()
                        .any(|l| l.trim_start().starts_with("deadhead")),
                    "{}: a `deadhead` command belongs in a `console` block, which runs:\n{}",
                    rel(&page),
                    block.text
                );
            }
        }
    }
}

/// A fresh copy of the fixture project, committed, with `origin/main` at that commit.
fn fixture() -> TempDir {
    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let path = entry.unwrap().path();
            let dest = to.join(path.file_name().unwrap());
            if path.is_dir() {
                copy(&path, &dest);
            } else {
                fs::copy(&path, &dest).unwrap();
            }
        }
    }
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("project");
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/book/fixture"),
        &root,
    );
    let repo = git2::Repository::init(&root).unwrap();
    let mut index = repo.index().unwrap();
    index
        .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
        .unwrap();
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let sig = git2::Signature::now("Docs", "docs@example.com").unwrap();
    let head = repo
        .commit(Some("HEAD"), &sig, &sig, "fixture", &tree, &[])
        .unwrap();
    repo.reference("refs/remotes/origin/main", head, false, "fixture")
        .unwrap();
    dir
}

/// Writes a block naming a `file` to that path under `dir`.
fn write_file(dir: &Path, block: &Block) {
    if let Some(file) = block.attr("file") {
        let dest = dir.join(file);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(dest, &block.text).unwrap();
    }
}

/// Runs one page's blocks, returning a line per command that exited with the wrong status.
#[cfg(unix)]
fn run_page(page: &Path) -> Vec<String> {
    let (blocks, _) = split(&fs::read_to_string(page).unwrap());
    if !blocks
        .iter()
        .any(|b| b.lang == "console" || b.attr("file").is_some())
    {
        return Vec::new();
    }
    let dir = fixture();
    let home = dir.path().join("home");
    fs::create_dir(&home).unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_deadhead")).parent().unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin.to_owned())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let mut cwd = dir.path().join("project");
    let mut failures = Vec::new();
    let mut seen: HashMap<(PathBuf, &str), std::process::Output> = HashMap::new();
    for block in &blocks {
        if block.attr("file").is_some() {
            seen.clear();
        }
        write_file(&cwd, block);
        if block.lang != "console" {
            continue;
        }
        let want: i32 = block.attr("status").map_or(0, |s| s.parse().unwrap());
        let excerpt = block.attrs.iter().any(|a| a == "excerpt");
        for (command, shown) in commands(&block.text) {
            if let Some(to) = command.strip_prefix("cd ") {
                cwd = cwd.join(to.trim());
                continue;
            }
            let key = (cwd.clone(), command);
            if let Some(out) = seen.get(&key) {
                failures.extend(verdict(page, command, out, want, excerpt.then_some(&shown)));
                continue;
            }
            if !reads_only(command) {
                seen.clear();
            }
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg(command)
                .current_dir(&cwd)
                .env("PATH", &path)
                .env("HOME", &home)
                .env("XDG_CONFIG_HOME", &home)
                .env("DEADHEAD_CACHE_DIR", home.join("cache"))
                .env("DEADHEAD_TRUST_STORE", home.join("trust.toml"))
                .env_remove("DEADHEAD_TRUST_REPO")
                .env("GIT_AUTHOR_NAME", "Docs")
                .env("GIT_AUTHOR_EMAIL", "docs@example.com")
                .env("GIT_COMMITTER_NAME", "Docs")
                .env("GIT_COMMITTER_EMAIL", "docs@example.com")
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            failures.extend(verdict(
                page,
                command,
                &out,
                want,
                excerpt.then_some(&shown),
            ));
            if reads_only(command) {
                seen.insert(key, out);
            }
        }
    }
    failures
}

/// Whether `command` leaves the project as it found it, so running it again before anything
/// else changes the project prints the same. The cache it fills changes no output.
#[cfg(unix)]
fn reads_only(command: &str) -> bool {
    command.starts_with("deadhead check ") || command.starts_with("deadhead graph ")
}

/// The failures `out` shows for `command`: a status other than `want`, a warning about an
/// unknown name, or a line of `shown` it did not print.
#[cfg(unix)]
fn verdict(
    page: &Path,
    command: &str,
    out: &std::process::Output,
    want: i32,
    shown: Option<&Vec<&str>>,
) -> Vec<String> {
    let mut failures = Vec::new();
    let stderr = String::from_utf8_lossy(&out.stderr);
    let warned = stderr
        .lines()
        .any(|l| l.starts_with("warning:") && l.contains("unknown"));
    if out.status.code() != Some(want) || warned {
        failures.push(format!(
            "{}: `{command}` exited {:?}, wanted {want}\n{}{stderr}",
            rel(page),
            out.status.code(),
            String::from_utf8_lossy(&out.stdout),
        ));
    }
    if let Some(shown) = shown
        && let Some(missing) = missing_line(shown, &out.stdout)
    {
        failures.push(format!(
            "{}: `{command}` printed no line `{missing}` after the ones before it\n{}",
            rel(page),
            String::from_utf8_lossy(&out.stdout),
        ));
    }
    failures
}

/// Each `$ ` command of a console block with the output lines shown after it.
fn commands(text: &str) -> Vec<(&str, Vec<&str>)> {
    let mut out: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in text.lines() {
        if let Some(command) = line.strip_prefix("$ ") {
            out.push((command, Vec::new()));
        } else if let Some((_, shown)) = out.last_mut() {
            shown.push(line);
        }
    }
    out
}

/// The first of `shown` that `stdout` does not print after the lines matched before it.
#[cfg(unix)]
fn missing_line<'a>(shown: &[&'a str], stdout: &[u8]) -> Option<&'a str> {
    let stdout = String::from_utf8_lossy(stdout);
    let mut printed = stdout.lines();
    shown
        .iter()
        .find(|want| !printed.any(|line| line == **want))
        .copied()
}

/// How many pages run at once: the load cap the suite keeps, see `.config/nextest.toml`.
#[cfg(unix)]
const PAGE_WORKERS: usize = 4;

#[cfg(unix)]
#[test]
fn book_commands_run() {
    let pages = pages();
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, Vec<String>)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..PAGE_WORKERS)
            .map(|_| {
                scope.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(page) = pages.get(i) else { break };
                        out.push((i, run_page(page)));
                    }
                    out
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect()
    });
    done.sort_by_key(|(i, _)| *i);
    let failures: Vec<String> = done.into_iter().flat_map(|(_, f)| f).collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Each metric section of a page, a `###` heading holding the name in backticks, keyed by
/// name with its text.
fn metric_sections(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        if line.starts_with("## ") {
            current = None;
        } else if let Some(name) = line.strip_prefix("### `").and_then(|l| l.strip_suffix('`')) {
            current = Some(name.to_owned());
            out.insert(name.to_owned(), String::new());
        } else if let Some(name) = &current {
            let section = out.get_mut(name).unwrap();
            section.push_str(line);
            section.push('\n');
        }
    }
    out
}

fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The cells of the facts row under a section's `| Kind |` header.
fn facts(section: &str) -> Vec<String> {
    let mut rows = section.lines().skip_while(|l| !l.starts_with("| Kind |"));
    let row = rows.nth(2).expect("a `| Kind |` table with one row");
    row.trim_matches('|')
        .split(" | ")
        .map(|c| c.trim().to_owned())
        .collect()
}

/// The toggleable passes that run by default once a library is configured, as
/// `deadhead_core::libraries` reads `[rules]`.
const LIBRARY_PASSES: [&str; 2] = ["library_duplicate", "library_near_duplicate"];

#[test]
fn metric_reference_agrees_with_the_code() {
    let page = fs::read_to_string(book_src().join("reference/metrics.md")).unwrap();
    let sections = metric_sections(&page);
    let mut documented: Vec<&str> = METRIC_DOCS.iter().map(|(name, _)| *name).collect();
    documented.sort_unstable();
    assert_eq!(
        sections.keys().map(String::as_str).collect::<Vec<_>>(),
        documented,
        "reference/metrics.md holds one section per metric"
    );
    let config = Config::default();
    let bundled: BTreeSet<String> =
        fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../deadhead-lua/lua/flags"))
            .unwrap()
            .map(|e| {
                let path = e.unwrap().path();
                path.file_stem().unwrap().to_string_lossy().into_owned()
            })
            .collect();
    let mut wrong = Vec::new();
    for (name, description) in METRIC_DOCS {
        let section = &sections[name];
        if !squash(section).contains(&squash(description)) {
            wrong.push(format!("{name}: description differs from METRIC_DOCS"));
        }
        let rule = BUILTIN_RULES
            .iter()
            .map(|r| (r, true))
            .chain(OPTIONAL_RULES.iter().map(|r| (r, false)))
            .find(|(r, _)| r.name() == name);
        let band = match rule.map(|(r, _)| r.kind()) {
            Some(RuleKind::Scalar { band }) => Some(band),
            _ => config.relational().get(name),
        };
        let on = match rule {
            Some((_, on)) => on,
            None => !TOGGLEABLE_RELATIONAL.contains(&name) || LIBRARY_PASSES.contains(&name),
        };
        let toggles = rule.is_some() || TOGGLEABLE_RELATIONAL.contains(&name);
        let cells = facts(section);
        let [_, band_cell, default_cell, gate_cell, config_cell] = &cells[..] else {
            wrong.push(format!("{name}: facts row has {} cells", cells.len()));
            continue;
        };
        let want_band = band.map_or("none".to_owned(), |(w, h)| format!("`[{w}, {h}]`"));
        if *band_cell != want_band {
            wrong.push(format!("{name}: band {band_cell}, code says {want_band}"));
        }
        let want_default = if on { "on" } else { "off" };
        if default_cell != want_default {
            wrong.push(format!(
                "{name}: default {default_cell}, code says {want_default}"
            ));
        }
        match (band, rule.map(|(r, _)| r.kind())) {
            (Some((_, high)), _) if !gate_cell.contains(&high.to_string()) => {
                wrong.push(format!("{name}: gate floor `{gate_cell}` omits {high}"));
            }
            (_, Some(RuleKind::Flag { .. })) if gate_cell != "always" => {
                wrong.push(format!("{name}: a flag always reaches the gate floor"));
            }
            _ => {}
        }
        if config_cell.contains("`[bands]`") != band.is_some() {
            wrong.push(format!(
                "{name}: `[bands]` in config cell disagrees with the code"
            ));
        }
        if config_cell.contains("`[rules]`") != toggles {
            wrong.push(format!(
                "{name}: `[rules]` in config cell disagrees with the code"
            ));
        }
        let script = format!("crates/deadhead-lua/lua/flags/{name}.lua");
        if bundled.contains(name) != section.contains(&script) {
            wrong.push(format!(
                "{name}: links {script} iff the flag is bundled Lua"
            ));
        }
        let (blocks, _) = split(section);
        if !blocks.iter().any(|b| {
            b.attrs.iter().any(|a| a == "excerpt")
                && commands(&b.text)
                    .iter()
                    .any(|(_, shown)| shown.iter().any(|l| l.contains(name)))
        }) {
            wrong.push(format!(
                "{name}: no `console,excerpt` example showing a finding"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The defaults the configuration page tabulates, against `deadhead config show`.
#[test]
fn configuration_defaults_agree_with_the_code() {
    let shown = std::process::Command::new(env!("CARGO_BIN_EXE_deadhead"))
        .args(["config", "show", "--no-config"])
        .output()
        .unwrap();
    let shown: toml::Table = String::from_utf8(shown.stdout).unwrap().parse().unwrap();
    let page = fs::read_to_string(book_src().join("reference/configuration.md")).unwrap();
    let (_, prose) = split(&page);
    let mut table: Option<&toml::Table> = Some(&shown);
    let mut wrong = Vec::new();
    for line in prose.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            table = match heading
                .strip_prefix("`[")
                .and_then(|h| h.strip_suffix("]`"))
            {
                Some(name) => shown.get(name).and_then(toml::Value::as_table),
                None if heading == "Top-level keys" => Some(&shown),
                None => None,
            };
            continue;
        }
        let Some(table) = table else { continue };
        let cells: Vec<&str> = line.trim_matches('|').split(" | ").map(str::trim).collect();
        let [key, _, default, ..] = &cells[..] else {
            continue;
        };
        let (Some(key), Some(default)) = (
            key.strip_prefix('`').and_then(|k| k.strip_suffix('`')),
            default.strip_prefix('`').and_then(|d| d.strip_suffix('`')),
        ) else {
            continue;
        };
        let Some(value) = table.get(key) else {
            continue;
        };
        if value.to_string() != default {
            wrong.push(format!(
                "`{key}`: page says {default}, `config show` says {value}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Every predicate a pattern query may call has a row in the syntax reference, and no row
/// names one that does not exist.
#[test]
fn pattern_syntax_documents_every_predicate() {
    let page = fs::read_to_string(book_src().join("reference/pattern-syntax.md")).unwrap();
    let rows: BTreeSet<String> = table_rows(&page, "| Predicate |")
        .into_iter()
        .map(|row| row[0].clone())
        .collect();
    let known: BTreeSet<String> = PredicateRegistry::builtin()
        .names()
        .into_iter()
        .map(|n| format!("`#{n}`"))
        .collect();
    assert_eq!(rows, known, "reference/pattern-syntax.md predicate table");
}

/// Every `scheme` block in the book compiles as a pattern query against the grammar its
/// `grammar=` attribute names, or the one its `file=<lang>.patterns.scm` path names.
#[test]
fn book_pattern_queries_compile() {
    let registry = Registry::new();
    let mut wrong = Vec::new();
    for page in pages() {
        let (blocks, _) = split(&fs::read_to_string(&page).unwrap());
        for block in blocks.iter().filter(|b| b.lang == "scheme") {
            let grammar = block.attr("grammar").or_else(|| {
                Path::new(block.attr("file")?)
                    .file_name()?
                    .to_str()?
                    .strip_suffix(".patterns.scm")
            });
            let Some(profile) = grammar.and_then(|g| registry.language(g)) else {
                wrong.push(format!("{}: a scheme block names no grammar", rel(&page)));
                continue;
            };
            if let Err(e) = compile_pattern_query(
                &profile.language,
                &block.text,
                &page,
                &[],
                &PredicateRegistry::builtin(),
            ) {
                wrong.push(format!("{}: {e}\n{}", rel(&page), block.text));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The rows of the table whose header row starts `header`, each split into trimmed cells.
fn table_rows(page: &str, header: &str) -> Vec<Vec<String>> {
    let (_, prose) = split(page);
    prose
        .lines()
        .skip_while(|l| !l.starts_with(header))
        .skip(2)
        .take_while(|l| l.starts_with('|'))
        .map(|l| {
            l.trim_matches('|')
                .split(" | ")
                .map(|c| c.trim().to_owned())
                .collect()
        })
        .collect()
}

fn yes_no(b: bool) -> String {
    (if b { "yes" } else { "no" }).to_owned()
}

/// The language table lists every grammar the registry ships, one row per profile in
/// registry order, with its extensions, its optional queries and its linkage model.
#[test]
fn language_table_agrees_with_the_registry() {
    let page = fs::read_to_string(book_src().join("reference/languages.md")).unwrap();
    let want: Vec<Vec<String>> = Registry::new()
        .profiles()
        .map(|p| {
            let name = match &p.dialect {
                Some(d) => format!("`{}` (`{d}` dialect)", p.name),
                None => format!("`{}`", p.name),
            };
            let extensions: Vec<String> = p.extensions.iter().map(|e| format!("`.{e}`")).collect();
            let model = linkage(&p.name).map_or("none".to_owned(), |l| {
                format!("{:?}", l.model).to_lowercase()
            });
            vec![
                name,
                extensions.join(", "),
                yes_no(p.scopes.is_some()),
                yes_no(p.imports.is_some()),
                model,
            ]
        })
        .collect();
    let got = table_rows(&page, "| Language |");
    assert_eq!(got, want, "reference/languages.md language table");
}

/// Which languages a set of tagging languages names: `all`, `all but ...` or `only ...`,
/// whichever lists fewer names.
fn language_set(tagged: &[&str], all: &[&str]) -> String {
    let missing: Vec<&str> = all
        .iter()
        .filter(|l| !tagged.contains(l))
        .copied()
        .collect();
    if missing.is_empty() {
        "all".to_owned()
    } else if missing.len() <= tagged.len() {
        format!("all but {}", missing.join(", "))
    } else {
        format!("only {}", tagged.join(", "))
    }
}

/// The capture table has one row per capture a concept query may use, and names the bundled
/// languages whose query tags it.
#[test]
fn capture_table_agrees_with_the_queries() {
    let page = fs::read_to_string(book_src().join("reference/languages.md")).unwrap();
    let registry = Registry::new();
    let bases: Vec<_> = registry
        .profiles()
        .filter(|p| p.dialect.is_none())
        .collect();
    let names: Vec<&str> = bases.iter().map(|p| &*p.name).collect();
    let captured: Vec<Vec<String>> = bases
        .iter()
        .map(|p| {
            let query = tree_sitter::Query::new(&p.language, &p.query).unwrap();
            query
                .capture_names()
                .iter()
                .map(|&c| c.to_owned())
                .collect()
        })
        .collect();
    let want: BTreeMap<String, String> = std::iter::once("function")
        .chain(ConceptName::ALL.iter().map(|c| c.capture()))
        .map(|capture| {
            let tagged: Vec<&str> = names
                .iter()
                .zip(&captured)
                .filter(|(_, caps)| caps.iter().any(|c| c == capture))
                .map(|(n, _)| *n)
                .collect();
            (format!("`@{capture}`"), language_set(&tagged, &names))
        })
        .collect();
    let got: BTreeMap<String, String> = table_rows(&page, "| Capture |")
        .into_iter()
        .map(|row| (row[0].clone(), row.last().unwrap().clone()))
        .collect();
    assert_eq!(got, want, "reference/languages.md capture table");
}

/// Every `toml` block in the book loads as a config file at the fixture's root, beside the
/// files its page shows, without an error or a warning, so a config a page shows is one
/// deadhead accepts as written.
#[test]
fn book_config_blocks_load() {
    let mut wrong = Vec::new();
    for page in pages() {
        let (blocks, _) = split(&fs::read_to_string(&page).unwrap());
        let dir = fixture();
        let root = dir.path().join("project");
        for block in &blocks {
            write_file(&root, block);
        }
        let source = root.join(".deadhead.toml");
        for block in blocks.iter().filter(|b| b.lang == "toml") {
            match Config::from_toml(&block.text, &source) {
                Ok(loaded) if loaded.warnings.is_empty() => {}
                Ok(loaded) => wrong.push(format!(
                    "{}: {:?}\n{}",
                    rel(&page),
                    loaded.warnings,
                    block.text
                )),
                Err(e) => wrong.push(format!("{}: {e}\n{}", rel(&page), block.text)),
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
