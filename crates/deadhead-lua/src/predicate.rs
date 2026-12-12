//! Query predicates a project declares as scripts. A script returns a module table whose
//! `test` answers one match: it receives the file's tree, then each argument of the call in
//! order, a capture as the id of the first node it bound (`nil` when it bound none) and a
//! literal as a string, and returns a boolean.

use deadhead_core::{
    MatchTest, NodeId, Predicate, PredicateArg, PredicateCx, PredicateError, RuleError, ScriptSpec,
};
use mlua::{IntoLua, Lua, Value, Variadic};

use crate::runtime::load_checked;
use crate::{FileRun, LuaError, Script, call_in_run};

/// The script function a predicate calls.
const TEST: &str = "test";

/// A query predicate answered by its declared script.
#[derive(Clone, Debug)]
pub struct LuaPredicate {
    spec: ScriptSpec,
    script: Script,
}

impl LuaPredicate {
    /// The predicate `spec` declares, its script run once on this thread, so a script that
    /// does not compile, targets another tree layout or defines no `test` fails here rather
    /// than at the first match.
    // deadhead-ignore: duplicate -- one constructor per script kind; the shared work is load_checked
    pub fn load(spec: &ScriptSpec) -> Result<Self, RuleError> {
        Ok(Self {
            script: load_checked(spec, TEST, RuleError::predicate)?,
            spec: spec.clone(),
        })
    }
}

/// One argument as the script receives it.
enum MatchArg<'a> {
    Node(Option<u32>),
    Text(&'a str),
}

impl IntoLua for MatchArg<'_> {
    fn into_lua(self, lua: &Lua) -> mlua::Result<Value> {
        match self {
            Self::Node(Some(n)) => Ok(Value::Number(f64::from(n))),
            Self::Node(None) => Ok(Value::Nil),
            Self::Text(s) => s.into_lua(lua),
        }
    }
}

impl Predicate for LuaPredicate {
    fn compile(&self, args: &[PredicateArg]) -> Result<MatchTest, String> {
        let args = args.to_vec();
        let predicate = self.clone();
        Ok(Box::new(move |cx| predicate.test(cx, &args)))
    }
}

impl LuaPredicate {
    fn test(&self, cx: &PredicateCx<'_>, args: &[PredicateArg]) -> Result<bool, PredicateError> {
        let fail =
            |message: String| PredicateError(RuleError::predicate(&self.spec, message).to_string());
        let Some((view, run)) = cx.file() else {
            return Err(fail(
                "a script predicate runs only in a pattern query".to_owned(),
            ));
        };
        let values: Variadic<MatchArg<'_>> = args
            .iter()
            .map(|a| match a {
                PredicateArg::Capture(c) => MatchArg::Node(cx.node(*c).map(NodeId::get)),
                PredicateArg::String(s) => MatchArg::Text(s),
            })
            .collect();
        let answer: Value = call_in_run(&self.script, TEST, FileRun::in_run(&view, run), values)
            .map_err(|e: LuaError| fail(e.to_string()))?;
        match answer {
            Value::Boolean(b) => Ok(b),
            other => Err(fail(format!(
                "`test` returned {}, not a boolean",
                other.type_name()
            ))),
        }
    }
}
