//! The script host a long-lived frontend swaps its trust policy in, since a user trusts a
//! repository's scripts with `deadhead trust` while the frontend keeps its engines.

use std::sync::{Arc, PoisonError, RwLock};

use deadhead_core::{
    Hosted, Predicate, Rule, RuleError, RuleKind, ScriptHost, ScriptPass, ScriptSpec,
};
use deadhead_lua::{LuaHost, Trust};

pub struct TrustHost(RwLock<LuaHost>);

impl TrustHost {
    // deadhead-ignore: low_cohesion -- a forwarding ScriptHost; every method reads the one shared `host`
    pub fn new(trust: Trust) -> Self {
        Self(RwLock::new(LuaHost::new(trust)))
    }

    pub fn reload(&self, trust: Trust) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = LuaHost::new(trust);
    }

    fn host(&self) -> std::sync::RwLockReadGuard<'_, LuaHost> {
        self.0.read().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ScriptHost for TrustHost {
    fn rule(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn Rule>>, RuleError> {
        self.host().rule(spec)
    }

    fn bundled(&self, name: &str, kind: RuleKind) -> Result<Arc<dyn Rule>, RuleError> {
        self.host().bundled(name, kind)
    }

    fn pass(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn ScriptPass>>, RuleError> {
        self.host().pass(spec)
    }

    fn predicate(&self, spec: &ScriptSpec) -> Result<Hosted<Arc<dyn Predicate>>, RuleError> {
        self.host().predicate(spec)
    }
}
