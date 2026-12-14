//! Modules: fetching what a module imports, joining the names up and running
//! each module once.
//!
//! The engine knows nothing of addresses or of where source text comes from;
//! the program running it says, through [`Modules`]. All that a graph needs is
//! fetched and parsed before any of it runs.
//!
//! A name imported is the exporter's own variable, seen from elsewhere, so it
//! changes as that does.

use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    sync::Arc,
};

use crate::{
    SyntaxError,
    ast::{Export, Module, Name},
    eval::{Abort, Eval},
    realm::{Interp, Limit, ROOT, Realm, ScriptError, Thrown},
    value::{Access, Kind, Member, Object, ObjectId, ScopeId, Value, lossy, text},
};

/// Most modules one realm holds.
const MAX_MODULES: usize = 512;
/// Most module source text one realm reads, in bytes.
const MAX_SOURCE: usize = 8 * 1024 * 1024;
/// Most `import()`s waiting at once, and most filled by one call.
const MAX_IMPORTS: usize = 1024;
/// Longest chain of one module passing on what another passes on.
const MAX_PASSED_ON: usize = 1000;

/// The name under which a module's own scope keeps its number.
pub(crate) const MODULE: &str = "%module";

/// Where modules come from.
pub trait Modules {
    /// The address of what `specifier` names, written in the module at `from`.
    /// `from` is empty for an `import()` in a script that is not a module.
    fn resolve(&mut self, from: &str, specifier: &str) -> Result<String, String>;

    /// What is at an address that [`resolve`](Self::resolve) gave.
    fn load(&mut self, address: &str) -> Result<ModuleSource, String>;
}

/// The source text of a module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleSource {
    pub text: String,
    /// Where it turned out to be, after any redirection: what its own imports
    /// are resolved from.
    pub address: String,
}

/// A module that has been read and not yet added to a realm.
struct Fetched {
    /// What it was asked for as.
    asked: Name,
    /// Where it turned out to be.
    address: Name,
    module: Module,
    /// The addresses of what it asks for.
    needs: Vec<Name>,
    /// Written out in a page, so that no address stands for it.
    anonymous: bool,
}

/// A module in a realm.
pub(crate) struct Record {
    pub address: Name,
    module: Arc<Module>,
    /// Where each export with a name of its own is in the module's list.
    named: std::collections::HashMap<Name, usize>,
    pub scope: ScopeId,
    /// Which record each request turned out to be.
    needs: Vec<usize>,
    /// Made when first asked for.
    namespace: Option<ObjectId>,
    pub meta: Option<ObjectId>,
    state: State,
}

enum State {
    New,
    Running,
    Done,
    /// What it threw, which everything that imports it gets.
    Failed(Value),
}

/// An `import()` whose module has to be fetched.
pub(crate) struct Wanted {
    from: Name,
    specifier: String,
    promise: ObjectId,
}

/// What an exported name turned out to be.
#[derive(Clone, PartialEq)]
enum Found {
    /// A variable of a module.
    Binding(usize, Name),
    /// All of a module.
    Namespace(usize),
}

/// Two `export *` give the same name to different things.
struct Ambiguous;

fn failure(message: String) -> ScriptError {
    ScriptError::Thrown { message, line: 1 }
}

impl Realm {
    /// Runs a module written out in full, with all it imports. Its imports are
    /// resolved from `address`, which does not come to stand for it.
    pub fn run_module(
        &mut self,
        address: &str,
        source: &str,
        modules: &mut dyn Modules,
    ) -> Result<(), ScriptError> {
        self.module_graph(address, Some(source), modules)
    }

    /// Runs the module at `address`, with all it imports. A module that has
    /// run is not run again.
    pub fn import(&mut self, address: &str, modules: &mut dyn Modules) -> Result<(), ScriptError> {
        self.module_graph(address, None, modules)
    }

    /// Fetches and runs what `import()` has asked for, which settles the
    /// promises it gave. To be called after [`run`](Self::run) and its like.
    pub fn load_imports(&mut self, modules: &mut dyn Modules) -> Result<(), ScriptError> {
        let mut filled = 0;
        while !self.interp.imports.is_empty() {
            for wanted in std::mem::take(&mut self.interp.imports) {
                filled += 1;
                if filled > MAX_IMPORTS {
                    self.interp.imports.clear();
                    return Err(ScriptError::Stopped {
                        limit: Limit::Steps,
                        line: 1,
                    });
                }
                self.fill(wanted, modules)?;
            }
        }
        Ok(())
    }

    fn fill(&mut self, wanted: Wanted, modules: &mut dyn Modules) -> Result<(), ScriptError> {
        let found = modules
            .resolve(&wanted.from, &wanted.specifier)
            .map_err(|error| failure(format!("{}: {error}", wanted.specifier)))
            .and_then(|address| {
                let address: Name = address.into();
                let graph = self.fetch(address.clone(), None, modules)?;
                Ok((address, graph))
            });
        let promise = wanted.promise;
        self.on_script_thread(move |interp| interp.settle_import(promise, found))
    }

    fn module_graph(
        &mut self,
        address: &str,
        source: Option<&str>,
        modules: &mut dyn Modules,
    ) -> Result<(), ScriptError> {
        let address: Name = address.into();
        let graph = self.fetch(address.clone(), source, modules)?;
        self.interp.failed_in = None;
        let ran = self.on_script_thread(move |interp| {
            let number = interp.add_modules(&address, graph)?;
            interp.evaluate(number)
        });
        let ran = ran.map_err(|error| match (error, self.interp.failed_in.take()) {
            (ScriptError::Thrown { message, line }, Some(address)) => ScriptError::Thrown {
                message: format!("{message} (in {address})"),
                line,
            },
            (error, _) => error,
        });
        if matches!(ran, Err(ScriptError::Stopped { .. })) {
            return ran;
        }
        // What it asked for with `import()` is wanted even if it then threw.
        let filled = self.load_imports(modules);
        ran.and(filled)
    }

    /// Reads the module at `address` and all it needs that the realm does not
    /// have. Nothing is run.
    fn fetch(
        &mut self,
        address: Name,
        source: Option<&str>,
        modules: &mut dyn Modules,
    ) -> Result<Vec<Fetched>, ScriptError> {
        let mut graph: Vec<Fetched> = Vec::new();
        let mut seen = HashSet::new();
        let mut waiting = VecDeque::from([address]);
        let mut written = source;
        while let Some(asked) = waiting.pop_front() {
            let anonymous = written.is_some();
            if !anonymous
                && (self.interp.registry.contains_key(&asked) || !seen.insert(asked.clone()))
            {
                continue;
            }
            let (source, address) = match written.take() {
                Some(source) => (source.to_owned(), asked.clone()),
                None => {
                    let found = modules
                        .load(&asked)
                        .map_err(|error| failure(format!("{asked}: {error}")))?;
                    (found.text, Name::from(found.address))
                }
            };
            self.interp.module_bytes = self.interp.module_bytes.saturating_add(source.len());
            if self.interp.module_bytes > MAX_SOURCE
                || self.interp.modules.len() + graph.len() >= MAX_MODULES
            {
                return Err(failure(format!("{address}: too many modules")));
            }
            let module = crate::parse_module(&source).map_err(|error| {
                ScriptError::Syntax(SyntaxError {
                    message: format!("{} (in {address})", error.message),
                    ..error
                })
            })?;
            let mut needs = Vec::with_capacity(module.requests.len());
            for specifier in &module.requests {
                let found: Name = modules
                    .resolve(&address, specifier)
                    .map_err(|error| failure(format!("{specifier} (in {address}): {error}")))?
                    .into();
                waiting.push_back(found.clone());
                needs.push(found);
            }
            graph.push(Fetched {
                asked,
                address,
                module,
                needs,
                anonymous,
            });
        }
        Ok(graph)
    }
}

impl Interp {
    /// Takes a fetched graph in and joins its names up, returning the number of
    /// the module at its head. If that cannot be done, none of it stays.
    fn add_modules(&mut self, head: &Name, graph: Vec<Fetched>) -> Eval<usize> {
        if graph.is_empty() {
            let known = self.registry.get(head).copied();
            return known.ok_or_else(|| self.type_error("the module has gone"));
        }
        // What was asked for was read first.
        let base = self.modules.len();
        for (at, fetched) in graph.iter().enumerate() {
            if !fetched.anonymous {
                self.registry.insert(fetched.asked.clone(), base + at);
            }
        }
        for fetched in graph {
            let needs = fetched.needs.iter().map(|a| self.registry[a]).collect();
            let named = fetched.module.exports.iter().enumerate();
            let named = named
                .filter_map(|(at, export)| match export {
                    Export::Local { name, .. }
                    | Export::Indirect { name, .. }
                    | Export::Namespace { name, .. } => Some((name.clone(), at)),
                    Export::Star { .. } => None,
                })
                .collect();
            let scope = self.new_scope(ROOT);
            self.modules.push(Record {
                address: fetched.address,
                module: Arc::new(fetched.module),
                named,
                scope,
                needs,
                namespace: None,
                meta: None,
                state: State::New,
            });
        }
        let joined = self.join_modules(base);
        if joined.is_err() {
            self.modules.truncate(base);
            self.registry.retain(|_, number| *number < base);
        }
        joined.map(|()| base)
    }

    /// Declares what the modules from `base` on declare, then gives each the
    /// names it imports.
    fn join_modules(&mut self, base: usize) -> Eval<()> {
        for number in base..self.modules.len() {
            let (module, scope) = self.module(number);
            self.step(1 + module.body.body.len() as u64)?;
            self.instantiate(scope, &module.body, number);
        }
        for number in base..self.modules.len() {
            self.link(number)?;
        }
        Ok(())
    }

    fn module(&self, number: usize) -> (Arc<Module>, ScopeId) {
        let record = &self.modules[number];
        (record.module.clone(), record.scope)
    }

    fn link(&mut self, number: usize) -> Eval<()> {
        let (module, scope) = self.module(number);
        for import in &module.imports {
            self.step(1)?;
            self.line = import.line;
            let target = self.modules[number].needs[import.from];
            let found = match &import.name {
                None => Found::Namespace(target),
                Some(name) => self.exported(target, name)?,
            };
            match found {
                Found::Namespace(of) => {
                    let all = Value::Object(self.namespace(of)?);
                    self.scope_mut(scope)
                        .declare(&import.local, Some(all), Access::Constant);
                }
                Found::Binding(of, local) => {
                    let from = self.modules[of].scope;
                    let Some(at) = self.scope(from).position(&local) else {
                        return Err(self.error(Thrown::Syntax, "an export has nothing behind it"));
                    };
                    let access = Access::Import {
                        scope: from,
                        at: at as u32,
                    };
                    self.scope_mut(scope)
                        .declare(&import.local, Some(Value::Undefined), access);
                }
            }
        }
        // What is passed on has to be there too, imported here or not.
        for export in &module.exports {
            if let Export::Indirect {
                from, import, line, ..
            } = export
            {
                self.line = *line;
                let target = self.modules[number].needs[*from];
                self.exported(target, import)?;
            }
        }
        Ok(())
    }

    /// What a module exports as `name`, which must be something.
    fn exported(&mut self, number: usize, name: &Name) -> Eval<Found> {
        let found = self.look_up(number, name, &mut HashSet::new());
        let message = match found {
            Ok(Some(found)) => return Ok(found),
            Ok(None) => "does not export",
            Err(Ambiguous) => "exports more than one",
        };
        let address = &self.modules[number].address;
        let message = format!("`{address}` {message} `{name}`");
        Err(self.error(Thrown::Syntax, message))
    }

    /// Follows a name to what it stands for, through the modules that pass it
    /// on. `seen` stops it going round in circles.
    fn look_up(
        &mut self,
        number: usize,
        name: &Name,
        seen: &mut HashSet<(usize, Name)>,
    ) -> Result<Option<Found>, Ambiguous> {
        self.spend(1);
        if seen.len() >= MAX_PASSED_ON || !seen.insert((number, name.clone())) {
            return Ok(None);
        }
        let record = &self.modules[number];
        let module = record.module.clone();
        if let Some(&at) = record.named.get(name) {
            return match &module.exports[at] {
                Export::Local { local, .. } => {
                    // What is exported may itself have been imported.
                    let taken = module.imports.iter().find(|i| i.local == *local);
                    let Some(import) = taken else {
                        return Ok(Some(Found::Binding(number, local.clone())));
                    };
                    let target = self.modules[number].needs[import.from];
                    match &import.name {
                        None => Ok(Some(Found::Namespace(target))),
                        Some(name) => self.look_up(target, name, seen),
                    }
                }
                Export::Indirect { from, import, .. } => {
                    let target = self.modules[number].needs[*from];
                    self.look_up(target, import, seen)
                }
                Export::Namespace { from, .. } => {
                    Ok(Some(Found::Namespace(self.modules[number].needs[*from])))
                }
                Export::Star { .. } => Ok(None),
            };
        }
        // `export *` does not pass `default` on.
        if &**name == "default" {
            return Ok(None);
        }
        let mut found = None;
        for export in &module.exports {
            if let Export::Star { from } = export {
                let target = self.modules[number].needs[*from];
                if let Some(this) = self.look_up(target, name, seen)? {
                    if found.as_ref().is_some_and(|other| *other != this) {
                        return Err(Ambiguous);
                    }
                    found = Some(this);
                }
            }
        }
        Ok(found)
    }

    /// The object with all a module exports on it, as `import * as` gives.
    fn namespace(&mut self, number: usize) -> Eval<ObjectId> {
        if let Some(made) = self.modules[number].namespace {
            return Ok(made);
        }
        let mut object = Object::new(None, Kind::Namespace(Vec::new()));
        object.extensible = false;
        let made = self.alloc(object);
        // Known before it is filled, as a module may export its own.
        self.modules[number].namespace = Some(made);

        let mut names = BTreeMap::new();
        let mut through = vec![number];
        let mut visited = HashSet::from([number]);
        while let Some(at) = through.pop() {
            let module = self.modules[at].module.clone();
            for export in &module.exports {
                self.step(1)?;
                match export {
                    Export::Local { name, .. }
                    | Export::Indirect { name, .. }
                    | Export::Namespace { name, .. } => {
                        if at == number || &**name != "default" {
                            names.insert(text(name), name.clone());
                        }
                    }
                    Export::Star { from } => {
                        let next = self.modules[at].needs[*from];
                        if visited.insert(next) {
                            through.push(next);
                        }
                    }
                }
            }
        }
        let mut members = Vec::with_capacity(names.len());
        for (key, name) in names {
            self.step(1)?;
            // A name that two give differently is left out.
            let member = match self.look_up(number, &name, &mut HashSet::new()) {
                Ok(Some(Found::Binding(of, local))) => {
                    let scope = self.modules[of].scope;
                    let Some(at) = self.scope(scope).position(&local) else {
                        continue;
                    };
                    Member::Binding(scope, at as u32)
                }
                Ok(Some(Found::Namespace(of))) => Member::Value(self.namespace(of)?),
                Ok(None) | Err(Ambiguous) => continue,
            };
            self.charge(64);
            members.push((key, member));
        }
        self.object_mut(made).kind = Kind::Namespace(members);
        Ok(made)
    }

    /// Runs a module, after those it imports that have not been run.
    fn evaluate(&mut self, head: usize) -> Eval<()> {
        // Those a module needs come before it. A circle is entered once.
        let mut order = Vec::new();
        let mut visited = HashSet::from([head]);
        let mut stack = vec![(head, 0)];
        while let Some((number, next)) = stack.pop() {
            let record = &self.modules[number];
            match record.needs.get(next) {
                Some(&need) if matches!(record.state, State::New) => {
                    stack.push((number, next + 1));
                    if visited.insert(need) {
                        stack.push((need, 0));
                    }
                }
                _ => order.push(number),
            }
        }
        for number in order {
            self.run_one(number)?;
        }
        Ok(())
    }

    fn run_one(&mut self, number: usize) -> Eval<()> {
        match &self.modules[number].state {
            State::New => {}
            State::Running | State::Done => return Ok(()),
            State::Failed(thrown) => return Err(Abort::Throw(thrown.clone(), self.line)),
        }
        self.modules[number].state = State::Running;
        let (module, scope) = self.module(number);
        let ran = self.run_module_body(scope, &module.body);
        self.modules[number].state = match &ran {
            Ok(()) => State::Done,
            Err(Abort::Throw(thrown, _)) => State::Failed(thrown.clone()),
            // Stopped part way: it is not to be run again.
            Err(_) => State::Failed(Value::Undefined),
        };
        if ran.is_err() {
            self.failed_in = Some(self.modules[number].address.clone());
        }
        ran
    }

    /// The module whose code `scope` is part of.
    fn module_of(&self, mut scope: ScopeId) -> Option<usize> {
        loop {
            let here = self.scope(scope);
            if let Some(at) = here.position(MODULE) {
                return match here.bindings[at].value {
                    Some(Value::Number(number)) => Some(number as usize),
                    _ => None,
                };
            }
            scope = here.parent?;
        }
    }

    /// `import.meta`
    pub(crate) fn import_meta(&mut self, scope: ScopeId) -> Value {
        let Some(number) = self.module_of(scope) else {
            return Value::Undefined;
        };
        if let Some(meta) = self.modules[number].meta {
            return Value::Object(meta);
        }
        let meta = self.plain();
        let url = Value::str(&self.modules[number].address);
        let key = text("url");
        self.define(meta, key, crate::value::Property::plain(url));
        self.modules[number].meta = Some(meta);
        Value::Object(meta)
    }

    /// `import(specifier)`: the promise is settled once the program running the
    /// realm has been asked for the module.
    pub(crate) fn import_call(&mut self, scope: ScopeId, specifier: &Value) -> Eval<Value> {
        let promise = self.new_promise();
        let from = self.module_of(scope);
        let from = from.map_or_else(|| "".into(), |n| self.modules[n].address.clone());
        match self.to_string(specifier) {
            Ok(_) if self.imports.len() >= MAX_IMPORTS => {
                let Abort::Throw(error, _) = self.range_error("too many `import()`s") else {
                    return Ok(Value::Object(promise));
                };
                self.settle(promise, error, true);
            }
            Ok(specifier) => {
                self.charge(specifier.len() * 2 + 64);
                self.imports.push(Wanted {
                    from,
                    specifier: lossy(&specifier),
                    promise,
                });
            }
            Err(Abort::Throw(thrown, _)) => self.settle(promise, thrown, true),
            Err(other) => return Err(other),
        }
        Ok(Value::Object(promise))
    }

    fn settle_import(
        &mut self,
        promise: ObjectId,
        found: Result<(Name, Vec<Fetched>), ScriptError>,
    ) -> Eval<()> {
        let ran = match found {
            Ok((address, graph)) => self.add_modules(&address, graph).and_then(|number| {
                self.evaluate(number)?;
                self.namespace(number)
            }),
            Err(ScriptError::Syntax(error)) => Err(self.error(Thrown::Syntax, error.message)),
            Err(ScriptError::Thrown { message, .. }) => Err(self.type_error(message)),
            Err(error) => Err(self.type_error(error.to_string())),
        };
        match ran {
            Ok(all) => self.resolve_promise(promise, Value::Object(all))?,
            Err(Abort::Throw(thrown, _)) => self.settle(promise, thrown, true),
            Err(other) => return Err(other),
        }
        Ok(())
    }
}
