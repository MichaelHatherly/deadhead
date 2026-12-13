//! One LuaJIT state per thread, holding the bundled `deadhead.tree` module and every script
//! it has loaded.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::{Arc, LazyLock};

use deadhead_core::{ConceptName, CorpusCx, DefKind, FileView, RuleError, ScriptSpec, put_str};
use mlua::{
    FromLuaMulti, Function, IntoLuaMulti, LightUserData, Lua, LuaOptions, StdLib, Table, Value,
};

use crate::corpus::{CorpusAbi, CorpusMarshal, Part};
use crate::ffi::{LAYOUT_VERSION, Marshal, TreeAbi};
use crate::watchdog::{Overrun, Reach, Slot, seconds};
use crate::{LuaError, Script};

const TREE_MODULE: &str = include_str!("../lua/deadhead/tree.lua");
const CORPUS_MODULE: &str = include_str!("../lua/deadhead/corpus.lua");
const FLAGS_MODULE: &str = include_str!("../lua/deadhead/flags.lua");

/// The modules every script may require, with the layout they read, hashed once.
pub(crate) fn modules_hash() -> blake3::Hash {
    static HASH: LazyLock<blake3::Hash> = LazyLock::new(|| {
        let mut h = blake3::Hasher::new();
        h.update(&LAYOUT_VERSION.to_le_bytes());
        for module in [TREE_MODULE, CORPUS_MODULE, FLAGS_MODULE] {
            put_str(&mut h, module);
        }
        h.finalize()
    });
    *HASH
}

thread_local! {
    static RUNTIME: RefCell<Option<Runtime>> = const { RefCell::new(None) };
}

/// Runs `function` from `script` on this thread's state, with a tree over `view` and then
/// `args` as its arguments. The state and the script load on first use.
pub fn call<R: FromLuaMulti>(
    script: &Script,
    function: &'static str,
    view: &FileView<'_>,
    args: impl IntoLuaMulti,
) -> Result<R, LuaError> {
    with_runtime(|runtime| runtime.call(script, function, FileRun::alone(view), args))
}

/// The file a callback's tree reads, and the run naming it when the callback is one of many
/// over the same file.
#[derive(Clone, Copy)]
pub(crate) struct FileRun<'a, 'v> {
    pub(crate) view: &'a FileView<'v>,
    pub(crate) run: Option<u64>,
}

impl<'a, 'v> FileRun<'a, 'v> {
    /// `view` under `run`. No other view may ever carry `run`, so the buffers built for the
    /// run's first callback serve the rest.
    pub(crate) fn in_run(view: &'a FileView<'v>, run: u64) -> Self {
        Self {
            view,
            run: Some(run),
        }
    }

    /// `view` for one callback, sharing no buffers.
    pub(crate) fn alone(view: &'a FileView<'v>) -> Self {
        Self { view, run: None }
    }
}

/// [`call`] for one of many callbacks over the same file, such as a predicate tested
/// against each match of a query, so the buffers built for the run's first callback serve
/// the rest.
pub(crate) fn call_in_run<R: FromLuaMulti>(
    script: &Script,
    function: &'static str,
    file: FileRun<'_, '_>,
    args: impl IntoLuaMulti,
) -> Result<R, LuaError> {
    with_runtime(|runtime| runtime.call(script, function, file, args))
}

/// Runs `function` from `script` on this thread's state, with a corpus over `cx` as its
/// argument. The pass reads `cx` through the corpus object until it returns.
pub fn call_corpus<R: FromLuaMulti>(
    script: &Script,
    function: &'static str,
    cx: &CorpusCx<'_>,
) -> Result<R, LuaError> {
    with_runtime(|runtime| runtime.call_corpus(script, function, cx))
}

/// Loads `script` on this thread's state and checks it defines `function`, so a script that
/// does not compile, targets another layout or lacks the function fails before any tree.
pub fn check(script: &Script, function: &'static str) -> Result<(), LuaError> {
    with_runtime(|runtime| runtime.function(script, function).map(drop))
}

/// The script `spec` declares, checked by [`check`] to define `function`; a failure is
/// reported through `error`, the constructor for the script's kind.
pub(crate) fn load_checked(
    spec: &ScriptSpec,
    function: &'static str,
    error: fn(&ScriptSpec, String) -> RuleError,
) -> Result<Script, RuleError> {
    let script = Script::new(spec.path.to_string_lossy(), Arc::clone(&spec.source));
    check(&script, function).map_err(|e| error(spec, e.to_string()))?;
    Ok(script)
}

/// Runs `f` on this thread's state, created on first use.
fn with_runtime<T>(f: impl FnOnce(&mut Runtime) -> Result<T, LuaError>) -> Result<T, LuaError> {
    RUNTIME.with(|cell| {
        let mut slot = cell.try_borrow_mut().map_err(|_| LuaError::Reentrant)?;
        let runtime = match &mut *slot {
            Some(runtime) => runtime,
            None => slot.insert(Runtime::new()?),
        };
        f(runtime)
    })
}

struct Runtime {
    lua: Lua,
    /// `tree.lua`'s private entry point, which wraps a generation in a tree object.
    enter: Function,
    /// `corpus.lua`'s, which wraps a generation in a corpus object.
    enter_corpus: Function,
    /// Owned through this pointer alone, since the state reads it by address.
    abi: NonNull<TreeAbi>,
    /// Likewise.
    corpus_abi: NonNull<CorpusAbi>,
    marshal: Marshal,
    generation: f64,
    modules: HashMap<blake3::Hash, Table>,
    /// The watchdog's view of this state, which times each call.
    slot: Arc<Slot>,
}

impl Runtime {
    fn new() -> Result<Self, LuaError> {
        // SAFETY: the FFI is what makes the state unsafe. Only `tree.lua` keeps a handle on
        // it, and it is unloaded before any script runs.
        let lua =
            unsafe { Lua::unsafe_new_with(StdLib::ALL_SAFE | StdLib::FFI, LuaOptions::new()) };
        let abi = NonNull::from(Box::leak(Box::new(TreeAbi::closed())));
        let corpus_abi = NonNull::from(Box::leak(Box::new(CorpusAbi::closed())));
        let (enter, enter_corpus) = load_modules(&lua, abi, corpus_abi)?;
        seal(&lua)?;
        let slot = Slot::watch(lua.state());
        Ok(Self {
            lua,
            enter,
            enter_corpus,
            abi,
            corpus_abi,
            marshal: Marshal::default(),
            generation: 0.0,
            modules: HashMap::new(),
            slot,
        })
    }

    fn call<R: FromLuaMulti>(
        &mut self,
        script: &Script,
        function: &'static str,
        file: FileRun<'_, '_>,
        args: impl IntoLuaMulti,
    ) -> Result<R, LuaError> {
        let f = self.function(script, function)?;
        let mut args = args.into_lua_multi(&self.lua)?;
        self.generation += 1.0;
        // A run past Lua's integers shares nothing, which costs time and never a result.
        let lua_run = file.run.and_then(|run| run.try_into().ok());
        args.push_front(lua_run.map_or(Value::Nil, Value::Integer));
        args.push_front(Value::Number(self.generation));
        args.push_front(Value::Function(f));
        // SAFETY: `abi` is the live allocation `new` leaked. `file`'s view outlives the call,
        // and `marshal` is not touched again until `close` below detaches the struct. A run
        // is never shared by two views, as `FileRun::in_run` requires.
        unsafe {
            self.marshal.open(self.abi.as_ptr(), file, self.generation);
        };
        self.slot.start(Reach::File, script.name_arc(), function);
        let result = self.enter.call::<R>(args);
        let overrun = self.slot.finish();
        // SAFETY: as above.
        unsafe { Marshal::close(self.abi.as_ptr()) };
        timed(result, overrun, script, function)
    }

    fn call_corpus<R: FromLuaMulti>(
        &mut self,
        script: &Script,
        function: &'static str,
        cx: &CorpusCx<'_>,
    ) -> Result<R, LuaError> {
        let f = self.function(script, function)?;
        let rules = self.rule_indices(cx)?;
        self.generation += 1.0;
        let pass = self.generation;
        let Self {
            lua,
            enter_corpus,
            abi,
            corpus_abi,
            marshal,
            generation,
            slot,
            ..
        } = self;
        let (tree_abi, corpus_abi) = (abi.as_ptr(), corpus_abi.as_ptr());
        let mut columns = CorpusMarshal::default();
        // SAFETY: `corpus_abi` is the live allocation `new` leaked. `cx` outlives the call,
        // and `columns` changes only through `load` until `close` below detaches the struct.
        unsafe { columns.open(corpus_abi, cx, pass) };
        slot.start(Reach::Corpus, script.name_arc(), function);
        let result = lua.scope(|scope| {
            let open = scope.create_function_mut(open_file(cx, marshal, generation, tree_abi))?;
            let load = scope.create_function_mut(load_part(cx, &mut columns, corpus_abi))?;
            enter_corpus.call::<R>((f, pass, open, load, rules))
        });
        let overrun = slot.finish();
        // SAFETY: both structs are the live allocations `new` leaked.
        unsafe {
            CorpusMarshal::close(corpus_abi);
            Marshal::close(tree_abi);
        }
        timed(result, overrun, script, function)
    }

    /// Each of `cx`'s rules by name, mapped to its index.
    fn rule_indices(&self, cx: &CorpusCx<'_>) -> Result<Table, LuaError> {
        let rules = self.lua.create_table()?;
        for (k, rule) in cx.rules.iter().enumerate() {
            rules.set(rule.name(), k)?;
        }
        Ok(rules)
    }

    /// `function` from `script`'s module table.
    fn function(&mut self, script: &Script, function: &str) -> Result<Function, LuaError> {
        match self.module(script)?.get(function)? {
            Value::Function(f) => Ok(f),
            _ => Err(LuaError::MissingFunction {
                script: script.name().to_owned(),
                function: function.to_owned(),
            }),
        }
    }

    /// `script`'s module table, run once per state and kept by content.
    fn module(&mut self, script: &Script) -> Result<Table, LuaError> {
        if let Some(module) = self.modules.get(&script.hash()) {
            return Ok(module.clone());
        }
        self.slot.start(Reach::File, script.name_arc(), CHUNK);
        let module = self
            .lua
            .load(script.source())
            .set_name(format!("@{}", script.name()))
            .eval::<Table>();
        let module = timed(module, self.slot.finish(), script, CHUNK)?;
        let declared: Option<u32> = module.get("layout")?;
        if declared != Some(LAYOUT_VERSION) {
            return Err(LuaError::Layout {
                script: script.name().to_owned(),
                declared,
                supported: LAYOUT_VERSION,
            });
        }
        self.modules.insert(script.hash(), module.clone());
        Ok(module)
    }
}

/// The corpus object's `open`: points the tree struct at `tree_abi` to one file of `cx`
/// under the next generation, and returns that generation.
///
/// `tree_abi` must be the live allocation `Runtime::new` leaked, and the struct detached
/// before `marshal` is used outside the pass.
fn open_file<'a>(
    cx: &'a CorpusCx<'_>,
    marshal: &'a mut Marshal,
    generation: &'a mut f64,
    tree_abi: *mut TreeAbi,
) -> impl FnMut(&Lua, usize) -> mlua::Result<f64> {
    move |_, file| {
        let digest = cx
            .files
            .get(file)
            .ok_or_else(|| mlua::Error::runtime(format!("deadhead.corpus: no file {file}")))?;
        *generation += 1.0;
        // SAFETY: `tree_abi` is the live allocation `new` leaked, and `digest` outlives the
        // pass. The caller detaches the struct before `marshal` is used again.
        unsafe { marshal.open(tree_abi, FileRun::alone(&digest.view()), *generation) };
        Ok(*generation)
    }
}

/// The corpus object's `load`: fills the part of `cx` a pass names into `columns`, the
/// columns `corpus_abi` points at.
fn load_part<'a>(
    cx: &'a CorpusCx<'_>,
    columns: &'a mut CorpusMarshal,
    corpus_abi: *mut CorpusAbi,
) -> impl FnMut(&Lua, mlua::LuaString) -> mlua::Result<()> {
    move |_, name| {
        let name = name.to_str()?;
        let part = Part::named(&name)
            .ok_or_else(|| mlua::Error::runtime(format!("deadhead.corpus: no part {name}")))?;
        // SAFETY: `corpus_abi` is the live allocation `new` leaked, and `cx` outlives the
        // pass. The caller detaches the struct before `columns` is used again.
        unsafe { columns.load(corpus_abi, cx, part) };
        Ok(())
    }
}

/// Loads the bundled modules into `lua`'s `package.loaded`, the tree and corpus modules
/// reading `abi` and `corpus_abi`, and returns their private entry points.
fn load_modules(
    lua: &Lua,
    abi: NonNull<TreeAbi>,
    corpus_abi: NonNull<CorpusAbi>,
) -> Result<(Function, Function), LuaError> {
    let concepts = lua.create_sequence_from(ConceptName::ALL.iter().map(|c| c.capture()))?;
    let def_kinds = lua.create_sequence_from(DefKind::all().map(DefKind::suffix))?;
    let (module, enter, wrap): (Table, Function, Function) =
        lua.load(TREE_MODULE).set_name("@deadhead/tree.lua").call((
            LightUserData(abi.as_ptr().cast()),
            LAYOUT_VERSION,
            concepts,
            def_kinds,
        ))?;
    let (corpus, enter_corpus): (Table, Function) = lua
        .load(CORPUS_MODULE)
        .set_name("@deadhead/corpus.lua")
        .call((
            LightUserData(corpus_abi.as_ptr().cast()),
            LAYOUT_VERSION,
            wrap,
        ))?;
    let loaded: Table = lua.globals().get::<Table>("package")?.get("loaded")?;
    loaded.set("deadhead.tree", module)?;
    loaded.set("deadhead.corpus", corpus)?;
    let is_alphanumeric = lua
        .create_function(|_, cp: u32| Ok(char::from_u32(cp).is_some_and(char::is_alphanumeric)))?;
    let flags: Table = lua
        .load(FLAGS_MODULE)
        .set_name("@deadhead/flags.lua")
        .call(is_alphanumeric)?;
    loaded.set("deadhead.flags", flags)?;
    Ok((enter, enter_corpus))
}

/// Takes the FFI away from scripts, and leaves `require` only what is preloaded.
fn seal(lua: &Lua) -> Result<(), LuaError> {
    let package: Table = lua.globals().get("package")?;
    let loaded: Table = package.get("loaded")?;
    loaded.set("ffi", Value::Nil)?;
    lua.globals().set("ffi", Value::Nil)?;
    // Trust hashes a declared script's bytes alone, so `require` keeps only the preload
    // searcher: a file it found by path, from the working directory or a system tree,
    // would run code no trust record covers.
    let loaders: Table = package.get("loaders")?;
    let preload: Function = loaders.get(1)?;
    package.set("loaders", lua.create_sequence_from([preload])?)?;
    package.set("path", "")?;
    package.set("cpath", "")?;
    Ok(())
}

/// What a timed error names when a script's top-level chunk ran past the limit.
const CHUNK: &str = "<top level>";

/// `result`, or the time-limit error when the watchdog stopped the call that returned it.
fn timed<R>(
    result: mlua::Result<R>,
    overrun: Option<Overrun>,
    script: &Script,
    function: &'static str,
) -> Result<R, LuaError> {
    match (result, overrun) {
        (Err(_), Some(overrun)) => Err(LuaError::TimedOut {
            script: script.name().to_owned(),
            function,
            limit: seconds(overrun.limit),
        }),
        (result, _) => Ok(result?),
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.slot.unwatch();
        // SAFETY: `abi` came from `Box::leak` in `new` and nothing else frees it. No Lua code
        // runs while the runtime drops, so the state never reads it again.
        drop(unsafe { Box::from_raw(self.abi.as_ptr()) });
        // SAFETY: likewise.
        drop(unsafe { Box::from_raw(self.corpus_abi.as_ptr()) });
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use deadhead_core::{CompiledLanguage, GrammarSource, ScanRules, digest_file};
    use deadhead_grammars::Registry;

    use super::{FileRun, Marshal, with_runtime};
    use crate::Script;

    const KIND: &str = r"
        return { layout = 3, kind = function(t) return t:kind(t:root()) end }
    ";

    // No parse yields a kind id between the grammar's table and the error node's 0xFFFF, so
    // the column is swapped after the struct is filled: the read must fail, not run past
    // the table.
    #[test]
    fn a_kind_id_past_the_kind_table_errors() {
        let profile = Registry::new().language("julia").unwrap().clone();
        let past = u16::try_from(profile.language.node_kind_count()).unwrap();
        let compiled = CompiledLanguage::new(profile).unwrap();
        let digest = digest_file(
            &compiled,
            ScanRules::default(),
            Path::new("f.jl"),
            b"f(x) = x\n",
        )
        .unwrap();
        let view = digest.view();
        let script = Script::new("kind.lua", KIND);
        for bad in [past, u16::MAX - 1] {
            let kinds = vec![bad; view.flat.node_count()];
            let err = with_runtime(|runtime| {
                let f = runtime.function(&script, "kind")?;
                runtime.generation += 1.0;
                let abi = runtime.abi.as_ptr();
                // SAFETY: as in `Runtime::call`; `kinds` spans the tree and outlives the call.
                unsafe {
                    runtime
                        .marshal
                        .open(abi, FileRun::alone(&view), runtime.generation);
                    (*abi).set_kinds(&kinds);
                }
                let result = runtime.enter.call::<String>((f, runtime.generation));
                // SAFETY: as above.
                unsafe { Marshal::close(abi) };
                Ok(result)
            })
            .unwrap()
            .unwrap_err();
            assert!(err.to_string().contains("out of bounds"), "{bad}: {err}");
        }
    }
}
