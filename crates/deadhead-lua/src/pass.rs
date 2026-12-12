//! Corpus passes a project declares as scripts. A script returns a module table whose
//! `run` reads the whole corpus through `deadhead.corpus` and returns a sequence of findings.
//! Each finding is a table holding a scalar's `value` (a flag's holds none), an optional
//! `label`, and its sites: either a `locations` sequence of site tables or, for one site,
//! the site's keys on the finding itself. A site is a corpus `unit`, or a `file` with a
//! 1-based `line` or a `node` id in that file's tree, and may carry its own `label`; the
//! finding's labels its first site when that site has none.

use deadhead_core::{
    CorpusCx, FileDigest, NodeId, PassReading, PassSite, RuleError, ScriptPass, ScriptSpec, line_of,
};
use mlua::{Table, Value};

use crate::rule::whole;
use crate::runtime::load_checked;
use crate::{LuaError, Script, call_corpus};

/// The script function a pass calls.
const RUN: &str = "run";

/// A corpus pass read by its declared script.
#[derive(Debug)]
pub struct LuaPass {
    spec: ScriptSpec,
    script: Script,
}

impl LuaPass {
    /// The pass `spec` declares, its script run once on this thread, so a script that does
    /// not compile, targets another layout or defines no `run` fails before any file is read.
    // deadhead-ignore: duplicate -- one constructor per script kind; the shared work is load_checked
    pub fn load(spec: &ScriptSpec) -> Result<Self, RuleError> {
        Ok(Self {
            script: load_checked(spec, RUN, RuleError::pass)?,
            spec: spec.clone(),
        })
    }
}

impl ScriptPass for LuaPass {
    fn read(&self, cx: &CorpusCx<'_>) -> Result<Vec<PassReading>, RuleError> {
        let findings: Table = call_corpus(&self.script, RUN, cx)
            .map_err(|e: LuaError| RuleError::pass(&self.spec, e.to_string()))?;
        let units = UnitIndex::new(cx.files);
        findings
            .sequence_values::<Value>()
            .enumerate()
            .map(|(i, v)| {
                let v = v.map_err(|e| RuleError::pass(&self.spec, e.to_string()))?;
                reading(cx.files, &units, v).map_err(|m| {
                    RuleError::pass(
                        &self.spec,
                        format!("finding {} returned by `run`: {m}", i + 1),
                    )
                })
            })
            .collect()
    }
}

/// Where each file's units start in the corpus numbering `deadhead.corpus` reads.
struct UnitIndex(Vec<usize>);

impl UnitIndex {
    fn new(files: &[FileDigest]) -> Self {
        let mut starts = vec![0];
        for f in files {
            starts.push(starts[starts.len() - 1] + f.view().units().len());
        }
        Self(starts)
    }

    /// The file and in-file index of corpus unit `u`.
    fn locate(&self, u: usize) -> Option<(usize, usize)> {
        if u >= self.0[self.0.len() - 1] {
            return None;
        }
        let file = self.0.partition_point(|&s| s <= u) - 1;
        Some((file, u - self.0[file]))
    }
}

fn reading(files: &[FileDigest], units: &UnitIndex, v: Value) -> Result<PassReading, String> {
    let Value::Table(t) = v else {
        return Err(format!("a finding is a table, not a {}", v.type_name()));
    };
    let value = count(&t, "value", usize::MAX)?;
    let label = text(&t, "label")?;
    let sites = match t.get::<Value>("locations").map_err(|e| e.to_string())? {
        Value::Nil => vec![site(files, units, &t, label.as_deref())?],
        Value::Table(list) => list
            .sequence_values::<Value>()
            .enumerate()
            .map(|(i, s)| match s.map_err(|e| e.to_string())? {
                Value::Table(s) => site(files, units, &s, label.as_deref().filter(|_| i == 0)),
                other => Err(format!(
                    "a location is a table, not a {}",
                    other.type_name()
                )),
            })
            .collect::<Result<_, _>>()?,
        other => {
            return Err(format!(
                "`locations` is a sequence of tables, not a {}",
                other.type_name()
            ));
        }
    };
    Ok(PassReading { value, sites })
}

/// One site, its label its own or else `label`, the finding's for its first site.
fn site(
    files: &[FileDigest],
    units: &UnitIndex,
    t: &Table,
    label: Option<&str>,
) -> Result<PassSite, String> {
    let label = text(t, "label")?
        .or_else(|| label.map(str::to_owned))
        .unwrap_or_default();
    let file = count(t, "file", usize::MAX)?;
    if let Some(f) = file.filter(|&f| f >= files.len()) {
        return Err(format!(
            "`file` {f} is not a file of the {}-file corpus",
            files.len()
        ));
    }
    let line = count(t, "line", usize::MAX)?;
    let node = count(t, "node", usize::MAX)?;
    let unit = count(t, "unit", usize::MAX)?;
    match (unit, file, line, node) {
        (Some(u), None, None, None) => unit_site(files, units, u, label),
        (None, Some(file), Some(line), None) if line > 0 => line_site(files, file, line, label),
        (None, Some(file), None, Some(node)) => node_site(files, file, node, label),
        _ => Err(
            "a site is a `unit`, or a `file` with a `line` of 1 or more or a `node`, \
                  and nothing else"
                .to_owned(),
        ),
    }
}

/// The site at corpus unit `u`.
fn unit_site(
    files: &[FileDigest],
    units: &UnitIndex,
    u: usize,
    label: String,
) -> Result<PassSite, String> {
    let (file, i) = units
        .locate(u)
        .ok_or_else(|| format!("`unit` {u} is not a unit of the corpus"))?;
    let view = files[file].view();
    let unit = &view.units()[i];
    Ok(PassSite {
        file,
        line: line_of(view.flat, unit.node()),
        unit: view.unit_name(unit).to_owned(),
        label,
    })
}

/// The site at 1-based `line` of `file`.
fn line_site(
    files: &[FileDigest],
    file: usize,
    line: usize,
    label: String,
) -> Result<PassSite, String> {
    let lines = files[file].source().lines().count().max(1);
    if line > lines {
        return Err(format!(
            "`line` {line} is past the end of file {file}, which has {lines} line(s)"
        ));
    }
    Ok(PassSite {
        file,
        line,
        unit: String::new(),
        label,
    })
}

/// The site at node `node` of `file`, named for the node when it is a function.
fn node_site(
    files: &[FileDigest],
    file: usize,
    node: usize,
    label: String,
) -> Result<PassSite, String> {
    let view = files[file].view();
    let count = view.flat.node_count();
    let node = u32::try_from(node)
        .ok()
        .filter(|&n| (n as usize) < count)
        .map(NodeId::new)
        .ok_or_else(|| format!("`node` {node} is not a node of file {file}"))?;
    let unit = if view.index.is_function(node) {
        view.node_name(node)
    } else {
        ""
    };
    Ok(PassSite {
        file,
        line: line_of(view.flat, node),
        unit: unit.to_owned(),
        label,
    })
}

/// `t[key]` as an integer in `[0, max]`, `None` when absent.
fn count(t: &Table, key: &str, max: usize) -> Result<Option<usize>, String> {
    match t.get::<Value>(key).map_err(|e| e.to_string())? {
        Value::Nil => Ok(None),
        Value::Integer(i) => usize::try_from(i)
            .ok()
            .filter(|&n| n <= max)
            .map(Some)
            .ok_or_else(|| format!("`{key}` {i} is not an integer in [0, {max}]")),
        Value::Number(v) => whole(v, max)
            .map(Some)
            .ok_or_else(|| format!("`{key}` {v} is not an integer in [0, {max}]")),
        other => Err(format!("`{key}` is a number, not a {}", other.type_name())),
    }
}

/// `t[key]` as a string, `None` when absent.
fn text(t: &Table, key: &str) -> Result<Option<String>, String> {
    match t.get::<Value>(key).map_err(|e| e.to_string())? {
        Value::Nil => Ok(None),
        Value::String(s) => Ok(Some(s.to_string_lossy())),
        other => Err(format!("`{key}` is a string, not a {}", other.type_name())),
    }
}
