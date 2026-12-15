//! A realm: one set of globals that scripts run against, and the limits that
//! keep a script from taking the program down with it.

use std::{
    any::Any,
    collections::{HashMap, VecDeque},
    sync::Arc,
};

use crate::{
    SyntaxError,
    ast::{Name, TemplateStrings, Text},
    builtins::{self, JOB_BYTES, Job, Reaction, State, Symbols},
    eval::{Abort, Eval},
    host::{Host, HostValue},
    modules::{Record, Wanted},
    regexp::Regex,
    value::{Kind, Object, ObjectId, Private, Scope, ScopeId, Slot, Value, lossy, text},
};

/// The stack a running script is given. The interpreter walks the syntax tree
/// by recursion, so a deep script needs a deep stack.
const STACK: usize = 64 * 1024 * 1024;
/// How much of it may be in use when another call starts. The rest is for what
/// the call does before the next one.
const STACK_FOR_CALLS: usize = 40 * 1024 * 1024;

/// What a script may use before it is stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Statements and expressions evaluated in one run.
    pub steps: u64,
    /// Bytes held by the realm, counted roughly. Nothing is collected yet, so
    /// this covers every object made since the realm was.
    pub memory: usize,
    /// Calls inside calls.
    pub calls: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            steps: 100_000_000,
            memory: 256 * 1024 * 1024,
            calls: 5_000,
        }
    }
}

/// Which limit a script ran into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    Steps,
    Memory,
}

/// Which `console` method was called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Log,
    Info,
    Warn,
    Error,
    Debug,
}

/// How a run failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptError {
    /// Nothing was run.
    Syntax(SyntaxError),
    /// Something was thrown and not caught.
    Thrown { message: String, line: u32 },
    /// The script was stopped. It cannot catch this.
    Stopped { limit: Limit, line: u32 },
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScriptError::Syntax(error) => write!(f, "{error}"),
            ScriptError::Thrown { message, line } => write!(f, "{line}: {message}"),
            ScriptError::Stopped { limit, line } => {
                let ran = match limit {
                    Limit::Steps => "ran for too long",
                    Limit::Memory => "used too much memory",
                };
                write!(f, "{line}: stopped: the script {ran}")
            }
        }
    }
}

impl std::error::Error for ScriptError {}

/// Globals that scripts run against, one after another, as the scripts of a
/// page do.
pub struct Realm {
    pub(crate) interp: Interp,
}

impl Default for Realm {
    fn default() -> Self {
        Realm::new()
    }
}

impl Realm {
    pub fn new() -> Realm {
        Realm::with_limits(Limits::default())
    }

    pub fn with_limits(limits: Limits) -> Realm {
        Realm {
            interp: Interp::new(limits),
        }
    }

    /// Where `console.log` and its like write. Until this is called, nowhere.
    pub fn on_console(&mut self, write: impl FnMut(Level, &str) + Send + 'static) {
        self.interp.console = Box::new(write);
    }

    /// Runs a script, returning the value of the last expression statement run
    /// outside functions, written as a console would show it.
    pub fn run(&mut self, source: &str) -> Result<String, ScriptError> {
        let program = crate::parse(source).map_err(ScriptError::Syntax)?;
        self.on_script_thread(|interp| {
            interp.run_program(&program)?;
            let last = std::mem::replace(&mut interp.last, Value::Undefined);
            Ok(interp.inspect(&last))
        })
    }

    /// Gives scripts a way to the program running them; see [`Host`]. To be
    /// done once, before any other script runs.
    pub fn attach(&mut self, prelude: &str, host: Box<dyn Host>) -> Result<(), ScriptError> {
        let program = crate::parse(prelude).map_err(ScriptError::Syntax)?;
        self.interp.host = Some(host);
        self.on_script_thread(|interp| {
            interp.run_program(&program)?;
            let function = std::mem::replace(&mut interp.last, Value::Undefined);
            interp.attach(&function)
        })
    }

    /// Calls one of the functions the prelude returned.
    pub fn invoke(
        &mut self,
        entry: &str,
        arguments: &[HostValue],
    ) -> Result<HostValue, ScriptError> {
        self.on_script_thread(|interp| interp.invoke(entry, arguments))
    }

    /// The host, if it is a `T`.
    pub fn host_mut<T: Host>(&mut self) -> Option<&mut T> {
        let host: &mut dyn Any = self.interp.host.as_deref_mut()?;
        host.downcast_mut()
    }

    /// Changes how many steps each run or call from now on may take.
    pub fn set_step_limit(&mut self, steps: u64) {
        self.interp.limits.steps = steps;
    }

    pub(crate) fn on_script_thread<T: Send>(
        &mut self,
        work: impl FnOnce(&mut Interp) -> Eval<T> + Send,
    ) -> Result<T, ScriptError> {
        let interp = &mut self.interp;
        let failed = |message| ScriptError::Thrown { message, line: 1 };
        std::thread::scope(|scope| {
            let thread = std::thread::Builder::new()
                .name("script".to_owned())
                .stack_size(STACK);
            match thread.spawn_scoped(scope, || interp.enter_script(work)) {
                Ok(running) => running
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                Err(error) => Err(failed(format!("the script could not start: {error}"))),
            }
        })
    }
}

/// Where on the stack the caller is. The stack grows down on every target.
#[inline(never)]
fn stack_address() -> usize {
    let here = 0u8;
    std::ptr::from_ref(std::hint::black_box(&here)) as usize
}

/// The objects the built-ins inherit from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Protos {
    pub object: ObjectId,
    pub function: ObjectId,
    pub array: ObjectId,
    pub string: ObjectId,
    pub number: ObjectId,
    pub boolean: ObjectId,
    pub regexp: ObjectId,
    pub error: ObjectId,
    pub type_error: ObjectId,
    pub range_error: ObjectId,
    pub reference_error: ObjectId,
    pub syntax_error: ObjectId,
    pub promise: ObjectId,
    pub map: ObjectId,
    pub set: ObjectId,
    pub weak_map: ObjectId,
    pub weak_set: ObjectId,
    pub date: ObjectId,
    pub symbol: ObjectId,
    /// What the iterators the engine makes inherit from, and then for each
    /// kind of list a parent of its own.
    pub iterator: ObjectId,
    pub walkers: [ObjectId; 5],
}

/// The errors the engine itself throws.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Thrown {
    Type,
    Range,
    Reference,
    Syntax,
}

/// Where `console` writes.
type Console = Box<dyn FnMut(Level, &str) + Send>;

pub(crate) struct Interp {
    pub objects: Vec<Object>,
    pub scopes: Vec<Scope>,
    free_scopes: Vec<ScopeId>,
    pub global: ObjectId,
    pub protos: Protos,
    pub limits: Limits,
    pub steps_left: u64,
    /// Bytes asked for since what is held was last added up.
    allocated: usize,
    /// How many calls are under way.
    pub calls: u32,
    stack_base: usize,
    /// The line being run.
    pub line: u32,
    pub console: Console,
    /// The arrays being joined, so that one inside itself is left out.
    pub joining: Vec<ObjectId>,
    /// The state of `Math.random`.
    pub random: u64,
    /// The value of the last expression statement run outside functions.
    pub last: Value,
    /// The symbols there are.
    pub symbols: Symbols,
    /// Names already turned into property keys.
    keys: HashMap<Name, Text>,
    /// Patterns already compiled, by their text and flags.
    pub regexps: HashMap<(Text, Text), Arc<Regex>>,
    /// What the prelude's functions reach.
    pub host: Option<Box<dyn Host>>,
    /// What the prelude returned.
    pub entries: Option<ObjectId>,
    /// What runs once the script that is running has finished.
    pub jobs: VecDeque<Job>,
    /// Promises rejected before anything asked how they turned out.
    pub unhandled: Vec<ObjectId>,
    /// How many private names classes have been given.
    pub private_names: u32,
    /// The strings made for each tagged template that has run.
    pub templates: HashMap<usize, (Arc<TemplateStrings>, ObjectId)>,
    pub modules: Vec<Record>,
    /// Which module each address stands for.
    pub registry: HashMap<Name, usize>,
    /// The `import()`s waiting for their modules to be fetched.
    pub imports: Vec<Wanted>,
    /// How much module source has been read, in bytes.
    pub module_bytes: usize,
    /// The address of the last module that did not run to its end.
    pub failed_in: Option<Name>,
}

/// The root scope, where top-level `let` and `const` live.
pub(crate) const ROOT: ScopeId = ScopeId(0);

/// Rough sizes, for counting what is held.
const OBJECT_BYTES: usize = 128;
const PROPERTY_BYTES: usize = 80;
const ELEMENT_BYTES: usize = 24;

impl Interp {
    /// A realm with nothing in it. It costs nothing to make, and stands in for
    /// one that has been lent to a waiting function.
    pub(crate) fn blank(limits: Limits) -> Interp {
        let none = ObjectId(0);
        Interp {
            objects: Vec::new(),
            scopes: Vec::new(),
            free_scopes: Vec::new(),
            global: none,
            protos: Protos {
                object: none,
                function: none,
                array: none,
                string: none,
                number: none,
                boolean: none,
                regexp: none,
                error: none,
                type_error: none,
                range_error: none,
                reference_error: none,
                syntax_error: none,
                promise: none,
                map: none,
                set: none,
                weak_map: none,
                weak_set: none,
                date: none,
                symbol: none,
                iterator: none,
                walkers: [none; 5],
            },
            limits,
            steps_left: limits.steps,
            allocated: 0,
            calls: 0,
            stack_base: 0,
            line: 1,
            console: Box::new(|_, _| {}),
            joining: Vec::new(),
            random: 1,
            last: Value::Undefined,
            symbols: Symbols::default(),
            keys: HashMap::new(),
            regexps: HashMap::new(),
            host: None,
            entries: None,
            jobs: VecDeque::new(),
            unhandled: Vec::new(),
            private_names: 0,
            templates: HashMap::new(),
            modules: Vec::new(),
            registry: HashMap::new(),
            imports: Vec::new(),
            module_bytes: 0,
            failed_in: None,
        }
    }

    fn new(limits: Limits) -> Interp {
        let mut interp = Interp::blank(limits);
        interp.scopes.push(Scope::new(None));
        interp.random = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |time| time.as_nanos() as u64)
            | 1;
        builtins::install(&mut interp);
        interp
    }

    /// Sets the limits up anew, does `work` and reports how it went.
    fn enter_script<T>(
        &mut self,
        work: impl FnOnce(&mut Interp) -> Eval<T>,
    ) -> Result<T, ScriptError> {
        self.stack_base = stack_address();
        self.steps_left = self.limits.steps;
        self.calls = 0;
        self.line = 1;
        self.last = Value::Undefined;
        self.joining.clear();
        let mut done = work(self);
        // What was queued runs before control goes back, whether or not the
        // script threw. A script that was stopped runs no more.
        if !matches!(done, Err(Abort::Stop(..)))
            && let Err(error) = self.run_jobs()
        {
            done = done.and(Err(error));
        }
        if matches!(done, Err(Abort::Stop(..))) {
            self.jobs.clear();
            self.unhandled.clear();
            self.imports.clear();
        }
        match done {
            Ok(value) => Ok(value),
            Err(Abort::Throw(value, line)) => {
                // Writing out what was thrown may call into the script.
                self.steps_left = 100_000;
                self.calls = 0;
                let message = self.describe_thrown(&value);
                Err(ScriptError::Thrown { message, line })
            }
            Err(Abort::Stop(limit, line)) => Err(ScriptError::Stopped { limit, line }),
            Err(Abort::ShortCircuit) => Err(ScriptError::Thrown {
                message: "a `?.` escaped its chain".to_owned(),
                line: self.line,
            }),
        }
    }

    pub(crate) fn describe_thrown(&mut self, value: &Value) -> String {
        if let Value::Object(id) = value
            && matches!(self.objects[id.0 as usize].kind, Kind::Error)
            && let Ok(message) = self.to_string(value)
        {
            return format!("uncaught {}", lossy(&message));
        }
        format!("uncaught {}", self.inspect(value))
    }

    /// Counts work done, and stops the script when it is too much.
    pub fn step(&mut self, count: u64) -> Eval<()> {
        let Some(left) = self.steps_left.checked_sub(count) else {
            return Err(Abort::Stop(Limit::Steps, self.line));
        };
        self.steps_left = left;
        if self.allocated > self.limits.memory / 4 {
            self.measure()?;
        }
        Ok(())
    }

    /// Counts work where there is no way to stop. The next step does.
    pub fn spend(&mut self, count: u64) {
        self.steps_left = self.steps_left.saturating_sub(count);
    }

    /// Counts memory asked for. The check is made at the next step.
    pub fn charge(&mut self, bytes: usize) {
        self.allocated = self.allocated.saturating_add(bytes);
    }

    /// Adds up what the realm holds.
    fn measure(&mut self) -> Eval<()> {
        self.allocated = 0;
        let mut strings = std::collections::HashSet::new();
        let mut held = 0usize;
        // Each compiled pattern once, however many objects share it.
        let mut patterns = std::collections::HashSet::new();
        for regex in self.regexps.values() {
            if patterns.insert(Arc::as_ptr(regex)) {
                held += regex.bytes();
            }
        }
        let mut string = |value: &Value| match value {
            Value::String(units) if strings.insert(Arc::as_ptr(units).cast::<u16>()) => {
                units.len() * 2
            }
            _ => 0,
        };
        for object in &self.objects {
            held += OBJECT_BYTES + object.properties.len() * PROPERTY_BYTES;
            for (_, private) in object.privates.iter().flat_map(|p| p.iter()) {
                held += PROPERTY_BYTES;
                if let Private::Field(value) = private {
                    held += string(value);
                }
            }
            for (_, property) in object.properties.iter() {
                if let Slot::Data(value) = &property.slot {
                    held += string(value);
                }
            }
            match &object.kind {
                Kind::Array(elements) => {
                    held += elements.len() * ELEMENT_BYTES;
                    held += elements.iter().flatten().map(&mut string).sum::<usize>();
                }
                Kind::Promise(data) => match &data.state {
                    State::Pending(reactions) => {
                        held += reactions.iter().map(Reaction::bytes).sum::<usize>();
                    }
                    State::Fulfilled(value) | State::Rejected(value) => held += string(value),
                },
                Kind::Collection(collection) => held += collection.bytes(&mut string),
                Kind::RegExp(regex) if patterns.insert(Arc::as_ptr(regex)) => {
                    held += regex.bytes();
                }
                _ => {}
            }
        }
        for scope in &self.scopes {
            held += OBJECT_BYTES + scope.bindings.len() * PROPERTY_BYTES;
            let values = scope.bindings.iter().filter_map(|b| b.value.as_ref());
            held += values.map(&mut string).sum::<usize>();
        }
        held += self.jobs.len() * JOB_BYTES;
        if held > self.limits.memory {
            return Err(Abort::Stop(Limit::Memory, self.line));
        }
        Ok(())
    }

    /// Whether another call may be started.
    pub fn too_deep(&self) -> bool {
        self.calls >= self.limits.calls
            || self.stack_base.saturating_sub(stack_address()) > STACK_FOR_CALLS
    }

    pub fn alloc(&mut self, object: Object) -> ObjectId {
        let id = ObjectId(u32::try_from(self.objects.len()).unwrap_or(u32::MAX));
        self.objects.push(object);
        self.charge(OBJECT_BYTES);
        id
    }

    pub fn object(&self, id: ObjectId) -> &Object {
        &self.objects[id.0 as usize]
    }

    pub fn object_mut(&mut self, id: ObjectId) -> &mut Object {
        &mut self.objects[id.0 as usize]
    }

    pub fn scope(&self, id: ScopeId) -> &Scope {
        &self.scopes[id.0 as usize]
    }

    pub fn scope_mut(&mut self, id: ScopeId) -> &mut Scope {
        &mut self.scopes[id.0 as usize]
    }

    pub fn new_scope(&mut self, parent: ScopeId) -> ScopeId {
        let scope = Scope::new(Some(parent));
        self.charge(OBJECT_BYTES);
        if let Some(id) = self.free_scopes.pop() {
            self.scopes[id.0 as usize] = scope;
            return id;
        }
        let id = ScopeId(u32::try_from(self.scopes.len()).unwrap_or(u32::MAX));
        self.scopes.push(scope);
        id
    }

    /// Keeps a scope, and those around it, for as long as the realm lasts.
    pub fn hold(&mut self, id: ScopeId) {
        let mut at = Some(id);
        while let Some(id) = at {
            let scope = self.scope_mut(id);
            if scope.held {
                return;
            }
            scope.held = true;
            at = scope.parent;
        }
    }

    /// Takes back a scope on leaving it, unless a function holds it.
    pub fn release(&mut self, id: ScopeId) {
        if !self.scope(id).held {
            self.scopes[id.0 as usize] = Scope::default();
            self.free_scopes.push(id);
        }
    }

    /// The property key for a name in the source.
    pub fn key(&mut self, name: &Name) -> Text {
        if let Some(key) = self.keys.get(name) {
            return key.clone();
        }
        let key = text(name);
        self.keys.insert(name.clone(), key.clone());
        key
    }

    /// Something to throw: an error object of the given kind.
    pub fn error(&mut self, kind: Thrown, message: impl AsRef<str>) -> Abort {
        let proto = match kind {
            Thrown::Type => self.protos.type_error,
            Thrown::Range => self.protos.range_error,
            Thrown::Reference => self.protos.reference_error,
            Thrown::Syntax => self.protos.syntax_error,
        };
        let error = self.make_error(proto, Some(text(message.as_ref())));
        Abort::Throw(Value::Object(error), self.line)
    }

    pub fn type_error(&mut self, message: impl AsRef<str>) -> Abort {
        self.error(Thrown::Type, message)
    }

    pub fn range_error(&mut self, message: impl AsRef<str>) -> Abort {
        self.error(Thrown::Range, message)
    }
}
