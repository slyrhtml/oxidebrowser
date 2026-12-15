//! Running the syntax tree.

mod private;
mod suspending;

pub(crate) use suspending::Coroutine;

use std::sync::Arc;

use crate::{
    ast::*,
    modules::MODULE,
    parser::DEFAULT,
    realm::{Interp, Limit, ROOT, Thrown},
    value::{
        Access, ClassData, Closure, FieldName, Kind, Object, ObjectId, Private, Property, ScopeId,
        Slot, Value, lossy, text,
    },
};

/// Why evaluation stopped short.
#[derive(Debug)]
pub(crate) enum Abort {
    /// A value was thrown, on the line given.
    Throw(Value, u32),
    /// A limit was reached. Nothing catches this.
    Stop(Limit, u32),
    /// A `?.` found nothing.
    ShortCircuit,
}

pub(crate) type Eval<T> = Result<T, Abort>;

/// How a statement ended.
enum Flow {
    Normal,
    Return(Value),
    Break(Option<Name>),
    Continue(Option<Name>),
}

/// What running code can see and where it declares things.
struct Frame {
    scope: ScopeId,
    /// Where `var` goes: the call's scope, or `None` for the global object.
    variables: Option<ScopeId>,
    this: Value,
    strict: bool,
    /// Where `super.name` looks above, in a method.
    home: Option<ObjectId>,
    /// In the constructor of a class that extends another: that constructor,
    /// and the prototype `new` wants the object to have.
    deriving: Option<(ObjectId, ObjectId)>,
}

/// How a pattern's names get their values.
#[derive(Clone, Copy)]
enum Give {
    /// The first one, of a `let`, `const` or parameter.
    First,
    Assign,
}

/// What can be assigned to.
enum Reference {
    Name(Name),
    Member(Value, Value),
    /// A private member: what has it, the name's number and the name.
    Private(Value, u32, Name),
}

/// What a loop does after its body ran.
fn after_body(flow: Flow, labels: &[Name]) -> Option<Flow> {
    match flow {
        Flow::Normal | Flow::Continue(None) => None,
        Flow::Continue(Some(label)) if labels.contains(&label) => None,
        Flow::Break(None) => Some(Flow::Normal),
        Flow::Break(Some(label)) if labels.contains(&label) => Some(Flow::Normal),
        other => Some(other),
    }
}

/// Whether a list of statements declares names that only it can see.
fn declares(body: &[Stmt]) -> bool {
    body.iter().any(|statement| {
        matches!(
            unlabelled(statement).kind,
            StmtKind::Declare(DeclKind::Let | DeclKind::Const, _)
                | StmtKind::Function(_)
                | StmtKind::Class(_)
        )
    })
}

fn unlabelled(mut statement: &Stmt) -> &Stmt {
    while let StmtKind::Labelled { body, .. } = &statement.kind {
        statement = body;
    }
    statement
}

/// Whether a pair is `__proto__: x`, which sets what is inherited from.
fn sets_proto(key: &Key, value: &Expr) -> bool {
    matches!(key, Key::Fixed(k) if **k == *text("__proto__"))
        && !matches!(value, Expr::Name(name) if &**name == "__proto__")
}

/// How an expression reads in an error message.
fn describe(expr: &Expr) -> String {
    match expr {
        Expr::Name(name) => name.to_string(),
        Expr::This => "this".to_owned(),
        Expr::Member {
            object,
            key: MemberKey::Name(name),
            ..
        } => format!("{}.{}", describe(object), lossy(name)),
        Expr::OptionalChain(inner) => describe(inner),
        Expr::Member {
            object,
            key: MemberKey::Private(name),
            ..
        } => format!("{}.{name}", describe(object)),
        Expr::SuperMember(MemberKey::Name(name)) => format!("super.{}", lossy(name)),
        _ => "this value".to_owned(),
    }
}

impl Interp {
    pub(crate) fn run_program(&mut self, program: &Program) -> Eval<()> {
        let mut frame = Frame {
            scope: ROOT,
            variables: None,
            this: Value::Object(self.global),
            strict: program.strict,
            home: None,
            deriving: None,
        };
        self.line = program.body.first().map_or(1, |s| s.line);
        // Checked before anything is declared, so that a script that cannot
        // start leaves nothing behind.
        for statement in &program.body {
            let mut taken = None;
            let mut check = |name: &Name| {
                if self.scope(ROOT).position(name).is_some() {
                    taken = Some(name.clone());
                }
            };
            match &unlabelled(statement).kind {
                StmtKind::Declare(DeclKind::Let | DeclKind::Const, list) => {
                    for declarator in list {
                        declarator.pattern.names(&mut check);
                    }
                }
                StmtKind::Class(class) => class.name.iter().for_each(&mut check),
                _ => {}
            }
            if let Some(taken) = taken {
                self.line = statement.line;
                let message = format!("`{taken}` has already been declared");
                return Err(self.error(Thrown::Syntax, message));
            }
        }
        let global = self.global;
        for name in &program.vars {
            let key = self.key(name);
            if self.get_own(global, &key).is_none() {
                let property = Property {
                    configurable: false,
                    ..Property::plain(Value::Undefined)
                };
                self.define(global, key, property);
            }
        }
        for statement in &program.body {
            match &unlabelled(statement).kind {
                StmtKind::Declare(kind @ (DeclKind::Let | DeclKind::Const), list) => {
                    for declarator in list {
                        self.declare_names(ROOT, &declarator.pattern, access_of(*kind));
                    }
                }
                StmtKind::Class(class) => {
                    if let Some(name) = &class.name {
                        self.scope_mut(ROOT).declare(name, None, Access::Changeable);
                    }
                }
                StmtKind::Function(function) => {
                    let Some(name) = &function.name else {
                        continue;
                    };
                    let key = self.key(name);
                    let value = self.closure(function, ROOT, &Value::Undefined, key.clone());
                    self.define(global, key, Property::plain(value));
                }
                _ => {}
            }
        }
        for statement in &program.body {
            self.exec(&mut frame, statement)?;
        }
        Ok(())
    }

    /// Declares what a list of statements declares, before any of it runs.
    fn hoist(&mut self, frame: &Frame, body: &[Stmt]) {
        for statement in body {
            match &unlabelled(statement).kind {
                StmtKind::Declare(kind @ (DeclKind::Let | DeclKind::Const), list) => {
                    for declarator in list {
                        self.declare_names(frame.scope, &declarator.pattern, access_of(*kind));
                    }
                }
                StmtKind::Class(class) => {
                    if let Some(name) = &class.name {
                        self.scope_mut(frame.scope)
                            .declare(name, None, Access::Changeable);
                    }
                }
                StmtKind::Function(function) => {
                    let Some(name) = &function.name else {
                        continue;
                    };
                    let key = self.key(name);
                    let value = self.closure(function, frame.scope, &Value::Undefined, key);
                    self.scope_mut(frame.scope)
                        .declare(name, Some(value), Access::Changeable);
                }
                _ => {}
            }
        }
    }

    fn exec_list(&mut self, frame: &mut Frame, body: &[Stmt]) -> Eval<Flow> {
        for statement in body {
            match self.exec(frame, statement)? {
                Flow::Normal => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Normal)
    }

    /// Runs statements with a scope of their own, if they need one.
    fn exec_block(&mut self, frame: &mut Frame, body: &[Stmt]) -> Eval<Flow> {
        if !declares(body) {
            return self.exec_list(frame, body);
        }
        let outside = self.enter(frame);
        self.hoist(frame, body);
        let ran = self.exec_list(frame, body);
        self.leave(frame, outside);
        ran
    }

    /// Starts a scope, returning the one it is inside.
    fn enter(&mut self, frame: &mut Frame) -> ScopeId {
        let outside = frame.scope;
        frame.scope = self.new_scope(outside);
        outside
    }

    fn leave(&mut self, frame: &mut Frame, outside: ScopeId) {
        self.release(frame.scope);
        frame.scope = outside;
    }

    fn exec(&mut self, frame: &mut Frame, statement: &Stmt) -> Eval<Flow> {
        self.line = statement.line;
        self.step(1)?;
        match &statement.kind {
            StmtKind::Expr(expr) => {
                let value = self.eval(frame, expr)?;
                if self.calls == 0 {
                    self.last = value;
                }
            }
            StmtKind::Declare(kind, list) => self.exec_declare(frame, *kind, list)?,
            StmtKind::Function(function) => self.declare_in_block(frame, function)?,
            StmtKind::Class(class) => self.exec_class(frame, class)?,
            StmtKind::ExportDefault(value) => self.exec_default(frame, value)?,
            StmtKind::Return(value) => {
                let value = match value {
                    Some(expr) => self.eval(frame, expr)?,
                    None => Value::Undefined,
                };
                return Ok(Flow::Return(value));
            }
            StmtKind::If { test, then, other } => {
                if self.eval_truth(frame, test)? {
                    return self.exec(frame, then);
                } else if let Some(other) = other {
                    return self.exec(frame, other);
                }
            }
            StmtKind::For { .. }
            | StmtKind::ForEach { .. }
            | StmtKind::While { .. }
            | StmtKind::DoWhile { .. } => return self.exec_loop(frame, statement, &[]),
            StmtKind::Break(label) => return Ok(Flow::Break(label.clone())),
            StmtKind::Continue(label) => return Ok(Flow::Continue(label.clone())),
            StmtKind::Labelled { .. } => return self.exec_labelled(frame, statement),
            StmtKind::Throw(value) => {
                let value = self.eval(frame, value)?;
                return Err(Abort::Throw(value, statement.line));
            }
            StmtKind::Try {
                block,
                handler,
                finalizer,
            } => return self.exec_try(frame, block, handler.as_ref(), finalizer.as_deref()),
            StmtKind::Switch { value, cases } => return self.exec_switch(frame, value, cases),
            StmtKind::Block(body) => return self.exec_block(frame, body),
            StmtKind::Empty => {}
        }
        Ok(Flow::Normal)
    }

    // What `exec` seldom does, or does with much to keep track of, is kept out
    // of it: a debug build gives every branch of a function its own stack, and
    // scripts recurse through `exec`.

    #[inline(never)]
    fn exec_declare(&mut self, frame: &mut Frame, kind: DeclKind, list: &[Declarator]) -> Eval<()> {
        for declarator in list {
            let value = match (&declarator.value, &declarator.pattern) {
                (Some(expr), Pattern::Name(name)) => {
                    let name = self.key(name);
                    Some(self.eval_named(frame, expr, &name)?)
                }
                (Some(expr), _) => Some(self.eval(frame, expr)?),
                (None, _) => None,
            };
            self.declare_value(frame, kind, &declarator.pattern, value)?;
        }
        Ok(())
    }

    fn declare_value(
        &mut self,
        frame: &mut Frame,
        kind: DeclKind,
        pattern: &Pattern,
        value: Option<Value>,
    ) -> Eval<()> {
        match (kind, value) {
            (DeclKind::Var, Some(value)) => self.bind(frame, pattern, value, Give::Assign),
            (DeclKind::Var, None) => Ok(()),
            (_, value) => {
                let value = value.unwrap_or(Value::Undefined);
                self.bind(frame, pattern, value, Give::First)
            }
        }
    }

    #[inline(never)]
    fn exec_class(&mut self, frame: &mut Frame, class: &Class) -> Eval<()> {
        if let Some(name) = &class.name {
            let key = self.key(name);
            let value = self.eval_class(frame, class, key)?;
            self.initialize(frame, name, value);
        }
        Ok(())
    }

    /// A function declaration inside a block, in code that is not strict, is
    /// also seen by the whole function once the block reaches it.
    #[inline(never)]
    fn exec_default(&mut self, frame: &mut Frame, value: &Expr) -> Eval<()> {
        let value = self.eval_named(frame, value, &text("default"))?;
        self.initialize(frame, &DEFAULT.into(), value);
        Ok(())
    }

    /// Declares what a module declares. Its functions can be called from then
    /// on, by modules that run before it.
    pub(crate) fn instantiate(&mut self, scope: ScopeId, body: &Program, number: usize) {
        self.hold(scope);
        for name in &body.vars {
            self.scope_mut(scope)
                .declare(name, Some(Value::Undefined), Access::Changeable);
        }
        for statement in &body.body {
            match &unlabelled(statement).kind {
                StmtKind::Declare(kind @ (DeclKind::Let | DeclKind::Const), list) => {
                    for declarator in list {
                        self.declare_names(scope, &declarator.pattern, access_of(*kind));
                    }
                }
                StmtKind::Class(class) => {
                    if let Some(name) = &class.name {
                        self.scope_mut(scope)
                            .declare(name, None, Access::Changeable);
                    }
                }
                StmtKind::ExportDefault(_) => {
                    let name = DEFAULT.into();
                    self.scope_mut(scope).declare(&name, None, Access::Constant);
                }
                StmtKind::Function(function) => {
                    let Some(name) = &function.name else {
                        continue;
                    };
                    let shown = if &**name == DEFAULT {
                        text("default")
                    } else {
                        self.key(name)
                    };
                    let value = self.closure(function, scope, &Value::Undefined, shown);
                    self.scope_mut(scope)
                        .declare(name, Some(value), Access::Changeable);
                }
                _ => {}
            }
        }
        let own = Some(Value::Number(number as f64));
        self.scope_mut(scope)
            .declare(&MODULE.into(), own, Access::Constant);
    }

    /// Runs the statements of a module that has been instantiated.
    pub(crate) fn run_module_body(&mut self, scope: ScopeId, body: &Program) -> Eval<()> {
        let mut frame = Frame {
            scope,
            variables: Some(scope),
            this: Value::Undefined,
            strict: true,
            home: None,
            deriving: None,
        };
        self.line = body.body.first().map_or(1, |s| s.line);
        for statement in &body.body {
            self.exec(&mut frame, statement)?;
        }
        Ok(())
    }

    fn declare_in_block(&mut self, frame: &Frame, function: &Function) -> Eval<()> {
        let outermost = match frame.variables {
            Some(variables) => variables == frame.scope,
            None => frame.scope == ROOT,
        };
        let Some(name) = &function.name else {
            return Ok(());
        };
        if frame.strict || outermost {
            return Ok(());
        }
        let value = self.read_name(frame, name)?;
        match frame.variables {
            Some(variables) => {
                self.scope_mut(variables)
                    .declare(name, Some(value), Access::Changeable);
            }
            None => {
                let (global, key) = (self.global, self.key(name));
                self.set(global, key, value, false)?;
            }
        }
        Ok(())
    }

    fn exec_labelled(&mut self, frame: &mut Frame, statement: &Stmt) -> Eval<Flow> {
        let mut labels = Vec::new();
        let mut inner = statement;
        while let StmtKind::Labelled { label, body } = &inner.kind {
            labels.push(label.clone());
            inner = body;
        }
        let flow = match inner.kind {
            StmtKind::For { .. }
            | StmtKind::ForEach { .. }
            | StmtKind::While { .. }
            | StmtKind::DoWhile { .. } => self.exec_loop(frame, inner, &labels)?,
            _ => self.exec(frame, inner)?,
        };
        Ok(match flow {
            Flow::Break(Some(label)) if labels.contains(&label) => Flow::Normal,
            other => other,
        })
    }

    fn exec_loop(&mut self, frame: &mut Frame, statement: &Stmt, labels: &[Name]) -> Eval<Flow> {
        self.line = statement.line;
        match &statement.kind {
            StmtKind::While { test, body } => {
                while self.eval_truth(frame, test)? {
                    self.step(1)?;
                    let flow = self.exec(frame, body)?;
                    if let Some(flow) = after_body(flow, labels) {
                        return Ok(flow);
                    }
                    self.line = statement.line;
                }
            }
            StmtKind::DoWhile { body, test } => loop {
                self.step(1)?;
                let flow = self.exec(frame, body)?;
                if let Some(flow) = after_body(flow, labels) {
                    return Ok(flow);
                }
                self.line = statement.line;
                if !self.eval_truth(frame, test)? {
                    break;
                }
            },
            StmtKind::For {
                init,
                test,
                update,
                body,
            } => {
                let lexical = init.as_deref().is_some_and(|init| {
                    matches!(
                        init.kind,
                        StmtKind::Declare(DeclKind::Let | DeclKind::Const, _)
                    )
                });
                let outside = frame.scope;
                if lexical {
                    self.enter(frame);
                    if let Some(init) = init {
                        self.hoist(frame, std::slice::from_ref(init));
                    }
                }
                let ran = self.exec_for(
                    frame,
                    init.as_deref(),
                    (test.as_ref(), update.as_ref()),
                    body,
                    (labels, lexical, statement.line),
                );
                if lexical {
                    self.leave(frame, outside);
                }
                return ran;
            }
            StmtKind::ForEach {
                of,
                declared,
                target,
                object,
                body,
            } => {
                let object = self.eval(frame, object)?;
                let lexical = matches!(declared, Some(DeclKind::Let | DeclKind::Const));
                let each = (*declared, target, &**body);
                if *of {
                    return self.exec_for_of(frame, object, each, lexical, labels);
                }
                let Value::Object(id) = object else {
                    return Ok(Flow::Normal);
                };
                for key in self.enumerable_keys(id)? {
                    // One deleted before its turn is skipped.
                    if !self.has_property(id, &key) {
                        continue;
                    }
                    let flow = self.exec_each(frame, each, Value::String(key), lexical)?;
                    if let Some(flow) = after_body(flow, labels) {
                        return Ok(flow);
                    }
                }
            }
            _ => return self.exec(frame, statement),
        }
        Ok(Flow::Normal)
    }

    fn exec_for(
        &mut self,
        frame: &mut Frame,
        init: Option<&Stmt>,
        (test, update): (Option<&Expr>, Option<&Expr>),
        body: &Stmt,
        (labels, lexical, line): (&[Name], bool, u32),
    ) -> Eval<Flow> {
        if let Some(init) = init {
            // A `for` written as part of the head does not change the last
            // value.
            match &init.kind {
                StmtKind::Expr(expr) => drop(self.eval(frame, expr)?),
                _ => drop(self.exec(frame, init)?),
            }
        }
        loop {
            self.line = line;
            self.step(1)?;
            if let Some(test) = test
                && !self.eval_truth(frame, test)?
            {
                return Ok(Flow::Normal);
            }
            let flow = self.exec(frame, body)?;
            if let Some(flow) = after_body(flow, labels) {
                return Ok(flow);
            }
            if lexical {
                self.next_turn(frame);
            }
            self.line = line;
            if let Some(update) = update {
                self.eval(frame, update)?;
            }
        }
    }

    /// Functions made in the body of a `for` keep the values of their own
    /// turn: if one was made, the next turn gets a scope of its own.
    fn next_turn(&mut self, frame: &mut Frame) {
        if !self.scope(frame.scope).held {
            return;
        }
        let current = frame.scope;
        let parent = self.scope(current).parent.unwrap_or(ROOT);
        let next = self.new_scope(parent);
        for at in 0..self.scope(current).bindings.len() {
            let binding = &self.scope(current).bindings[at];
            let (name, value, access) =
                (binding.name.clone(), binding.value.clone(), binding.access);
            self.scope_mut(next).declare(&name, value, access);
        }
        frame.scope = next;
    }

    /// One turn of a `for … in` or `for … of`.
    fn exec_each(
        &mut self,
        frame: &mut Frame,
        (declared, target, body): (Option<DeclKind>, &Pattern, &Stmt),
        value: Value,
        lexical: bool,
    ) -> Eval<Flow> {
        self.step(1)?;
        if lexical && let Some(kind) = declared {
            let outside = self.enter(frame);
            self.declare_names(frame.scope, target, access_of(kind));
            let ran = match self.bind(frame, target, value, Give::First) {
                Ok(()) => self.exec(frame, body),
                Err(error) => Err(error),
            };
            self.leave(frame, outside);
            return ran;
        }
        self.bind(frame, target, value, Give::Assign)?;
        self.exec(frame, body)
    }

    fn exec_for_of(
        &mut self,
        frame: &mut Frame,
        object: Value,
        each: (Option<DeclKind>, &Pattern, &Stmt),
        lexical: bool,
        labels: &[Name],
    ) -> Eval<Flow> {
        let mut at = 0;
        loop {
            let Some(value) = self.next_of(&object, &mut at)? else {
                return Ok(Flow::Normal);
            };
            let flow = self.exec_each(frame, each, value, lexical)?;
            if let Some(flow) = after_body(flow, labels) {
                return Ok(flow);
            }
        }
    }

    /// The element of an iterable at `at`, which is moved on; `None` at the
    /// end. Arrays, strings, `arguments`, maps and sets are the iterables there are.
    fn next_of(&mut self, value: &Value, at: &mut usize) -> Eval<Option<Value>> {
        match value {
            Value::String(units) => {
                let Some(&first) = units.get(*at) else {
                    return Ok(None);
                };
                let paired = (0xd800..0xdc00).contains(&first)
                    && units
                        .get(*at + 1)
                        .is_some_and(|u| (0xdc00..0xe000).contains(u));
                let end = *at + if paired { 2 } else { 1 };
                let piece = Value::String(units[*at..end].into());
                *at = end;
                return Ok(Some(piece));
            }
            Value::Object(id) => match &self.object(*id).kind {
                Kind::Array(elements) => {
                    let Some(element) = elements.get(*at) else {
                        return Ok(None);
                    };
                    let element = element.clone().unwrap_or(Value::Undefined);
                    *at += 1;
                    return Ok(Some(element));
                }
                Kind::Boxed(Value::String(units)) => {
                    let string = Value::String(units.clone());
                    return self.next_of(&string, at);
                }
                Kind::Collection(_) => {
                    // For these, `at` is the number of the next entry.
                    if let Some(next) = self.next_entry(*id, *at) {
                        return Ok(next.map(|(after, item)| {
                            *at = after;
                            item
                        }));
                    }
                }
                Kind::Arguments => {
                    let length = self.length_of(*id)?;
                    if *at >= length {
                        return Ok(None);
                    }
                    let element = self.get(*id, &text(&at.to_string()))?;
                    *at += 1;
                    return Ok(Some(element));
                }
                _ => {}
            },
            _ => {}
        }
        Err(self.type_error("this value cannot be looped over with `of` or spread"))
    }

    /// Everything an iterable gives.
    pub(crate) fn spread_into(&mut self, value: &Value, into: &mut Vec<Value>) -> Eval<()> {
        let mut at = 0;
        while let Some(element) = self.next_of(value, &mut at)? {
            self.step(1)?;
            self.charge(24);
            into.push(element);
        }
        Ok(())
    }

    fn exec_try(
        &mut self,
        frame: &mut Frame,
        block: &[Stmt],
        handler: Option<&Catch>,
        finalizer: Option<&[Stmt]>,
    ) -> Eval<Flow> {
        let calls = self.calls;
        let mut ran = self.exec_block(frame, block);
        if let (Err(Abort::Throw(value, _)), Some(handler)) = (&ran, handler) {
            let value = value.clone();
            self.calls = calls;
            let outside = self.enter(frame);
            ran = self.exec_catch(frame, handler, value);
            self.leave(frame, outside);
        }
        if let Some(finalizer) = finalizer
            && !matches!(ran, Err(Abort::Stop(..)))
        {
            match self.exec_block(frame, finalizer)? {
                Flow::Normal => {}
                // Leaving the `finally` wins over what was under way.
                other => return Ok(other),
            }
        }
        ran
    }

    fn exec_catch(&mut self, frame: &mut Frame, handler: &Catch, thrown: Value) -> Eval<Flow> {
        if let Some(parameter) = &handler.parameter {
            self.declare_names(frame.scope, parameter, Access::Changeable);
            self.bind(frame, parameter, thrown, Give::First)?;
        }
        self.exec_block(frame, &handler.body)
    }

    fn exec_switch(&mut self, frame: &mut Frame, value: &Expr, cases: &[Case]) -> Eval<Flow> {
        let value = self.eval(frame, value)?;
        let scoped = cases.iter().any(|case| declares(&case.body));
        let outside = frame.scope;
        if scoped {
            self.enter(frame);
            for case in cases {
                self.hoist(frame, &case.body);
            }
        }
        let ran = self.exec_cases(frame, &value, cases);
        if scoped {
            self.leave(frame, outside);
        }
        ran
    }

    fn exec_cases(&mut self, frame: &mut Frame, value: &Value, cases: &[Case]) -> Eval<Flow> {
        let mut start = None;
        for (at, case) in cases.iter().enumerate() {
            let Some(test) = &case.test else {
                continue;
            };
            let test = self.eval(frame, test)?;
            self.weigh(&test)?;
            if crate::ops::strict_equals(value, &test) {
                start = Some(at);
                break;
            }
        }
        let start = start.or_else(|| cases.iter().position(|case| case.test.is_none()));
        for case in &cases[start.unwrap_or(cases.len())..] {
            match self.exec_list(frame, &case.body)? {
                Flow::Normal => {}
                Flow::Break(None) => break,
                other => return Ok(other),
            }
        }
        Ok(Flow::Normal)
    }

    // Patterns.

    /// Declares a pattern's names, which have no value until they are bound.
    fn declare_names(&mut self, scope: ScopeId, pattern: &Pattern, access: Access) {
        pattern.names(&mut |name| self.scope_mut(scope).declare(name, None, access));
    }

    /// Gives the names in a pattern their parts of `value`.
    fn bind(&mut self, frame: &mut Frame, pattern: &Pattern, value: Value, how: Give) -> Eval<()> {
        match pattern {
            Pattern::Name(name) => match how {
                Give::First => self.initialize(frame, name, value),
                Give::Assign => self.write_name(frame, name, value)?,
            },
            Pattern::Member(target) => {
                let reference = self.reference(frame, target)?;
                self.write(frame, &reference, value)?;
            }
            Pattern::Array { elements, rest } => {
                let mut at = 0;
                // Asked even of an empty pattern, to refuse what is no list.
                if elements.is_empty() && rest.is_none() {
                    self.next_of(&value, &mut at)?;
                }
                for element in elements {
                    self.step(1)?;
                    let next = self.next_of(&value, &mut at)?;
                    if let Some(element) = element {
                        let next = next.unwrap_or(Value::Undefined);
                        self.bind_element(frame, element, next, how)?;
                    }
                }
                if let Some(rest) = rest {
                    let mut left = Vec::new();
                    while let Some(next) = self.next_of(&value, &mut at)? {
                        self.step(1)?;
                        self.charge(24);
                        left.push(Some(next));
                    }
                    let left = Value::Object(self.array(left));
                    self.bind(frame, rest, left, how)?;
                }
            }
            Pattern::Object { properties, rest } => {
                if value.is_nullish() {
                    let what = if matches!(value, Value::Null) {
                        "null"
                    } else {
                        "undefined"
                    };
                    return Err(self.type_error(format!("cannot destructure {what}")));
                }
                let mut taken = Vec::new();
                for (key, element) in properties {
                    self.step(1)?;
                    let key = self.eval_property_key(frame, key)?;
                    let part = self.get_member(&value, &Value::String(key.clone()))?;
                    self.bind_element(frame, element, part, how)?;
                    taken.push(key);
                }
                if let Some(rest) = rest {
                    let from = self.to_object(&value)?;
                    let left = self.plain();
                    for key in self.own_keys(from, true)? {
                        self.step(1 + taken.len() as u64 / 8)?;
                        if !taken.contains(&key) {
                            self.charge(80);
                            let part = self.get(from, &key)?;
                            self.define(left, key, Property::plain(part));
                        }
                    }
                    self.bind(frame, rest, Value::Object(left), how)?;
                }
            }
        }
        Ok(())
    }

    fn bind_element(
        &mut self,
        frame: &mut Frame,
        element: &Element,
        mut value: Value,
        how: Give,
    ) -> Eval<()> {
        if matches!(value, Value::Undefined)
            && let Some(default) = &element.default
        {
            value = match &element.pattern {
                Pattern::Name(name) => {
                    let name = self.key(name);
                    self.eval_named(frame, default, &name)?
                }
                _ => self.eval(frame, default)?,
            };
        }
        self.bind(frame, &element.pattern, value, how)
    }

    // Names.

    fn find(&self, mut scope: ScopeId, name: &str) -> Option<(ScopeId, usize)> {
        loop {
            if let Some(at) = self.scope(scope).position(name) {
                return Some((scope, at));
            }
            scope = self.scope(scope).parent?;
        }
    }

    /// Where the value of a binding is kept: an imported name's is with the
    /// module it came from.
    fn follow(&self, scope: ScopeId, at: usize) -> (ScopeId, usize) {
        match self.scope(scope).bindings[at].access {
            Access::Import { scope, at } => (scope, at as usize),
            _ => (scope, at),
        }
    }

    fn read_name(&mut self, frame: &Frame, name: &Name) -> Eval<Value> {
        if let Some((scope, at)) = self.find(frame.scope, name) {
            let (scope, at) = self.follow(scope, at);
            return match &self.scope(scope).bindings[at].value {
                Some(value) => Ok(value.clone()),
                None => Err(self.too_early(name)),
            };
        }
        let (global, key) = (self.global, self.key(name));
        if self.has_property(global, &key) {
            return self.get(global, &key);
        }
        Err(self.error(Thrown::Reference, format!("`{name}` is not defined")))
    }

    fn too_early(&mut self, name: &str) -> Abort {
        let message = format!("`{name}` cannot be used before its declaration");
        self.error(Thrown::Reference, message)
    }

    fn write_name(&mut self, frame: &Frame, name: &Name, value: Value) -> Eval<()> {
        if let Some((scope, at)) = self.find(frame.scope, name) {
            let binding = &self.scope(scope).bindings[at];
            if binding.value.is_none() {
                return Err(self.too_early(name));
            }
            match binding.access {
                Access::Changeable => self.scope_mut(scope).bindings[at].value = Some(value),
                Access::OwnName if !frame.strict => {}
                Access::Constant | Access::OwnName | Access::Import { .. } => {
                    let message = format!("`{name}` is a constant and cannot be assigned to");
                    return Err(self.type_error(message));
                }
            }
            return Ok(());
        }
        let (global, key) = (self.global, self.key(name));
        if frame.strict && !self.has_property(global, &key) {
            return Err(self.error(Thrown::Reference, format!("`{name}` is not defined")));
        }
        self.set(global, key, value, frame.strict)
    }

    /// Gives a `let` or `const` its first value.
    fn initialize(&mut self, frame: &Frame, name: &Name, value: Value) {
        if let Some((scope, at)) = self.find(frame.scope, name) {
            self.scope_mut(scope).bindings[at].value = Some(value);
        }
    }

    // Expressions.

    fn eval_truth(&mut self, frame: &mut Frame, expr: &Expr) -> Eval<bool> {
        let value = self.eval(frame, expr)?;
        Ok(crate::ops::truth(&value))
    }

    /// Evaluates what is being given a name, which an unnamed function takes.
    fn eval_named(&mut self, frame: &mut Frame, expr: &Expr, name: &Text) -> Eval<Value> {
        match expr {
            Expr::Function(function) if function.name.is_none() => {
                Ok(self.lambda(frame, function, frame.scope, name.clone()))
            }
            Expr::Class(class) if class.name.is_none() => {
                self.eval_class(frame, class, name.clone())
            }
            _ => self.eval(frame, expr),
        }
    }

    fn eval(&mut self, frame: &mut Frame, expr: &Expr) -> Eval<Value> {
        self.step(1)?;
        Ok(match expr {
            Expr::Number(value) => Value::Number(*value),
            Expr::String(value) => Value::String(value.clone()),
            Expr::Boolean(value) => Value::Boolean(*value),
            Expr::Null => Value::Null,
            Expr::This => self.this_of(frame)?,
            Expr::Name(name) => self.read_name(frame, name)?,
            Expr::Template { pieces, values } => self.eval_template(frame, pieces, values)?,
            Expr::RegExp { pattern, flags } => self.regexp(&text(pattern), &text(flags))?,
            Expr::Array(elements) => self.eval_array(frame, elements)?,
            Expr::Object(properties) => self.eval_object(frame, properties)?,
            Expr::Function(function) => self.eval_function(frame, function),
            Expr::Class(_)
            | Expr::SuperCall(_)
            | Expr::SuperMember(_)
            | Expr::Destructure { .. }
            | Expr::Import(_)
            | Expr::ImportMeta
            | Expr::TaggedTemplate { .. }
            | Expr::PrivateIn { .. }
            | Expr::Await(_) => self.eval_rare(frame, expr)?,
            Expr::Unary { op, value } => self.eval_unary(frame, *op, value)?,
            Expr::Update {
                increment,
                prefix,
                target,
            } => {
                let reference = self.reference(frame, target)?;
                self.update(frame, &reference, *increment, *prefix)?
            }
            Expr::Binary { op, left, right } => {
                let left = self.eval(frame, left)?;
                let right = self.eval(frame, right)?;
                self.binary(*op, left, right)?
            }
            Expr::Logical { op, left, right } => {
                let left = self.eval(frame, left)?;
                if settled(*op, &left) {
                    left
                } else {
                    self.eval(frame, right)?
                }
            }
            Expr::Assign { op, target, value } => self.eval_assign(frame, *op, target, value)?,
            Expr::Conditional { test, then, other } => {
                if self.eval_truth(frame, test)? {
                    self.eval(frame, then)?
                } else {
                    self.eval(frame, other)?
                }
            }
            Expr::Call {
                callee,
                arguments,
                optional,
            } => self.eval_call(frame, callee, arguments, *optional)?,
            Expr::New { callee, arguments } => {
                let function = self.eval(frame, callee)?;
                let arguments = self.eval_items(frame, arguments)?;
                if !self.is_constructor(&function) {
                    let message = format!("{} is not a constructor", describe(callee));
                    return Err(self.type_error(message));
                }
                self.construct(&function, &arguments)?
            }
            Expr::Member {
                object,
                key,
                optional,
            } => {
                let base = self.eval(frame, object)?;
                if *optional && base.is_nullish() {
                    return Err(Abort::ShortCircuit);
                }
                self.member(frame, &base, key)?
            }
            Expr::OptionalChain(inner) => match self.eval(frame, inner) {
                Err(Abort::ShortCircuit) => Value::Undefined,
                other => other?,
            },
            Expr::Sequence(list) => {
                let mut last = Value::Undefined;
                for expr in list {
                    last = self.eval(frame, expr)?;
                }
                last
            }
        })
    }

    #[inline(never)]
    fn eval_rare(&mut self, frame: &mut Frame, expr: &Expr) -> Eval<Value> {
        Ok(match expr {
            Expr::Class(class) => {
                let name = match &class.name {
                    Some(name) => self.key(name),
                    None => text(""),
                };
                self.eval_class(frame, class, name)?
            }
            Expr::SuperCall(arguments) => self.eval_super_call(frame, arguments)?,
            Expr::Import(specifier) => {
                let specifier = self.eval(frame, specifier)?;
                self.import_call(frame.scope, &specifier)?
            }
            Expr::ImportMeta => self.import_meta(frame.scope),
            Expr::TaggedTemplate {
                tag,
                strings,
                values,
            } => self.eval_tagged(frame, tag, strings, values)?,
            Expr::PrivateIn { name, object } => {
                let object = self.eval(frame, object)?;
                Value::Boolean(self.has_private(frame.scope, name, &object)?)
            }
            Expr::SuperMember(key) => self.eval_super_member(frame, key)?.0,
            Expr::Destructure { pattern, value } => {
                let value = self.eval(frame, value)?;
                self.bind(frame, pattern, value.clone(), Give::Assign)?;
                value
            }
            // The parser allows none where this is what would run it.
            Expr::Await(_) => return Err(self.error(Thrown::Syntax, "`await` cannot be here")),
            _ => Value::Undefined,
        })
    }

    /// `base.key` or `base[key]`.
    fn member(&mut self, frame: &mut Frame, base: &Value, key: &MemberKey) -> Eval<Value> {
        if let MemberKey::Private(name) = key {
            let number = self.private_name(frame.scope, name)?;
            return self.get_private(base, number, name);
        }
        let key = self.eval_key(frame, key)?;
        self.get_member(base, &key)
    }

    fn eval_key(&mut self, frame: &mut Frame, key: &MemberKey) -> Eval<Value> {
        match key {
            MemberKey::Name(name) => Ok(Value::String(name.clone())),
            MemberKey::Computed(expr) => self.eval(frame, expr),
            MemberKey::Private(_) => {
                Err(self.error(Thrown::Syntax, "a private member cannot be used here"))
            }
        }
    }

    #[inline(never)]
    fn eval_tagged(
        &mut self,
        frame: &mut Frame,
        tag: &Expr,
        strings: &Arc<TemplateStrings>,
        values: &[Expr],
    ) -> Eval<Value> {
        let (function, this) = self.callee(frame, tag)?;
        let mut arguments = vec![self.template_object(strings)];
        for value in values {
            arguments.push(self.eval(frame, value)?);
        }
        if !self.is_callable(&function) {
            let message = format!("{} is not a function", describe(tag));
            return Err(self.type_error(message));
        }
        self.call(&function, this, &arguments)
    }

    /// The strings a tag is given: one frozen array for each place in the
    /// source, made the first time it is run.
    fn template_object(&mut self, strings: &Arc<TemplateStrings>) -> Value {
        let place = Arc::as_ptr(strings) as usize;
        if let Some((_, made)) = self.templates.get(&place) {
            return Value::Object(*made);
        }
        let units: usize = strings.raw.iter().map(|raw| raw.len()).sum();
        self.charge(units * 4);
        let raw = strings.raw.iter().cloned().map(Value::String).map(Some);
        let raw = self.array(raw.collect());
        let cooked = strings.cooked.iter().cloned();
        let cooked = cooked.map(|c| Some(c.map_or(Value::Undefined, Value::String)));
        let cooked = self.array(cooked.collect());
        self.define(cooked, text("raw"), Property::fixed(Value::Object(raw)));
        for id in [raw, cooked] {
            let object = self.object_mut(id);
            object.frozen = true;
            object.extensible = false;
        }
        // Holding the source keeps another from taking its place.
        self.templates.insert(place, (strings.clone(), cooked));
        Value::Object(cooked)
    }

    fn eval_template(
        &mut self,
        frame: &mut Frame,
        pieces: &[Text],
        values: &[Expr],
    ) -> Eval<Value> {
        let mut units = Vec::new();
        for (at, piece) in pieces.iter().enumerate() {
            units.extend_from_slice(piece);
            if let Some(expr) = values.get(at) {
                let value = self.eval(frame, expr)?;
                let value = self.to_string(&value)?;
                units.extend_from_slice(&value);
            }
            self.check_length(units.len())?;
        }
        self.string_value(units)
    }

    fn eval_array(&mut self, frame: &mut Frame, items: &[Option<Item>]) -> Eval<Value> {
        let mut elements = Vec::with_capacity(items.len());
        for item in items {
            match item {
                None => elements.push(None),
                Some(Item {
                    value,
                    spread: false,
                }) => elements.push(Some(self.eval(frame, value)?)),
                Some(Item { value, .. }) => {
                    let value = self.eval(frame, value)?;
                    let mut spread = Vec::new();
                    self.spread_into(&value, &mut spread)?;
                    elements.extend(spread.into_iter().map(Some));
                }
            }
            self.check_elements(elements.len())?;
        }
        Ok(Value::Object(self.array(elements)))
    }

    fn eval_items(&mut self, frame: &mut Frame, items: &[Item]) -> Eval<Vec<Value>> {
        let mut values = Vec::with_capacity(items.len());
        for item in items {
            let value = self.eval(frame, &item.value)?;
            if item.spread {
                self.spread_into(&value, &mut values)?;
                self.check_elements(values.len())?;
            } else {
                values.push(value);
            }
        }
        Ok(values)
    }

    fn eval_object(
        &mut self,
        frame: &mut Frame,
        properties: &[crate::ast::Property],
    ) -> Eval<Value> {
        let id = self.plain();
        for property in properties {
            self.charge(80);
            match property {
                crate::ast::Property::Pair { key, value } => {
                    let proto = sets_proto(key, value);
                    let key = self.eval_property_key(frame, key)?;
                    let value = self.eval_named(frame, value, &key)?;
                    self.define_pair(id, key, value, proto);
                }
                crate::ast::Property::Accessor { key, set, function } => {
                    let key = self.eval_property_key(frame, key)?;
                    self.define_accessor(frame, id, key, *set, function);
                }
                crate::ast::Property::Spread(expr) => {
                    let value = self.eval(frame, expr)?;
                    self.copy_properties(&value, id)?;
                }
                // The parser leaves none outside patterns.
                crate::ast::Property::Default { .. } => {
                    return Err(self.type_error("this object cannot be made"));
                }
            }
        }
        Ok(Value::Object(id))
    }

    fn define_pair(&mut self, id: ObjectId, key: Text, value: Value, proto: bool) {
        if !proto {
            self.define(id, key, Property::plain(value));
            return;
        }
        match value {
            Value::Object(proto) => self.object_mut(id).proto = Some(proto),
            Value::Null => self.object_mut(id).proto = None,
            _ => {}
        }
    }

    fn define_accessor(
        &mut self,
        frame: &Frame,
        id: ObjectId,
        key: Text,
        set: bool,
        function: &Arc<Function>,
    ) {
        let made = self.closure(function, frame.scope, &frame.this, key.clone());
        let (mut get, mut setter) = match self.get_own(id, &key).map(|p| p.slot) {
            Some(Slot::Accessor { get, set }) => (get, set),
            _ => (None, None),
        };
        if set {
            setter = made.object();
        } else {
            get = made.object();
        }
        let property = Property {
            slot: Slot::Accessor { get, set: setter },
            ..Property::plain(Value::Undefined)
        };
        self.define(id, key, property);
    }

    fn eval_property_key(&mut self, frame: &mut Frame, key: &Key) -> Eval<Text> {
        match key {
            Key::Fixed(key) => Ok(key.clone()),
            Key::Private(_) => {
                Err(self.error(Thrown::Syntax, "a private member cannot be used here"))
            }
            Key::Computed(expr) => {
                let value = self.eval(frame, expr)?;
                self.property_key(&value)
            }
        }
    }

    /// Makes the function value of a function written in the script.
    pub(crate) fn closure(
        &mut self,
        function: &Arc<Function>,
        scope: ScopeId,
        this: &Value,
        name: Text,
    ) -> Value {
        let this = if function.arrow {
            this.clone()
        } else {
            Value::Undefined
        };
        self.hold(scope);
        let closure = Closure {
            function: function.clone(),
            scope,
            this,
            name: self.function_name(name),
            home: None,
            class: None,
        };
        let proto = Some(self.protos.function);
        Value::Object(self.alloc(Object::new(proto, Kind::Closure(Box::new(closure)))))
    }

    /// A function written as an expression. An arrow takes `super` as well as
    /// `this` from around it.
    fn lambda(
        &mut self,
        frame: &Frame,
        function: &Arc<Function>,
        scope: ScopeId,
        name: Text,
    ) -> Value {
        let value = self.closure(function, scope, &frame.this, name);
        if function.arrow && frame.home.is_some() {
            self.set_home(&value, frame.home);
        }
        value
    }

    fn set_home(&mut self, function: &Value, home: Option<ObjectId>) {
        if let Some(id) = function.object()
            && let Kind::Closure(closure) = &mut self.object_mut(id).kind
        {
            closure.home = home;
        }
    }

    fn eval_function(&mut self, frame: &mut Frame, function: &Arc<Function>) -> Value {
        let Some(name) = &function.name else {
            return self.lambda(frame, function, frame.scope, text(""));
        };
        // A named function expression can see its own name.
        let scope = self.new_scope(frame.scope);
        let key = self.key(name);
        let value = self.closure(function, scope, &frame.this, key);
        self.scope_mut(scope)
            .declare(name, Some(value.clone()), Access::OwnName);
        value
    }

    // Classes.

    fn this_of(&mut self, frame: &Frame) -> Eval<Value> {
        if frame.deriving.is_some() && matches!(frame.this, Value::Undefined) {
            let message = "`super()` has to be called before `this` is used";
            return Err(self.error(Thrown::Reference, message));
        }
        Ok(frame.this.clone())
    }

    /// Makes the constructor function and prototype of a class.
    fn eval_class(&mut self, frame: &mut Frame, class: &Class, name: Text) -> Eval<Value> {
        // The class sees its own name, even where it has not been given out.
        let outside = self.enter(frame);
        if let Some(name) = &class.name {
            self.scope_mut(frame.scope)
                .declare(name, None, Access::Constant);
        }
        let made = self.build_class(frame, class, name);
        self.leave(frame, outside);
        made
    }

    fn build_class(&mut self, frame: &mut Frame, class: &Class, name: Text) -> Eval<Value> {
        // What the prototype and the constructor inherit from.
        let mut above = (Some(self.protos.object), self.protos.function);
        let mut derived = false;
        if let Some(parent) = &class.parent {
            let parent = self.eval(frame, parent)?;
            match parent {
                Value::Null => above.0 = None,
                Value::Object(id) if self.is_constructor(&parent) => {
                    let proto = self.get(id, &text("prototype"))?;
                    if !matches!(proto, Value::Object(_) | Value::Null) {
                        return Err(self.type_error("the parent's `prototype` is not an object"));
                    }
                    above = (proto.object(), id);
                    derived = true;
                }
                _ => return Err(self.type_error("a class can only extend a constructor")),
            }
        }
        let prototype = self.alloc(Object::new(above.0, Kind::Plain));
        let value = self.closure(&class.constructor, frame.scope, &Value::Undefined, name);
        let Value::Object(constructor) = value else {
            return Err(self.type_error("the class could not be made"));
        };
        self.object_mut(constructor).proto = Some(above.1);
        self.set_home(&value, Some(prototype));
        let fixed = Property::fixed(Value::Object(prototype));
        self.define(constructor, text("prototype"), fixed);
        self.define(
            prototype,
            text("constructor"),
            Property::hidden(value.clone()),
        );

        let mut data = ClassData {
            derived,
            methods: Vec::new(),
            fields: Vec::new(),
        };
        let mut statics = Vec::new();
        let mut static_methods = Vec::new();
        self.declare_privates(frame.scope, &class.members);
        for member in &class.members {
            self.step(1)?;
            self.charge(80);
            let on = if member.is_static {
                constructor
            } else {
                prototype
            };
            let (key, private) = match &member.key {
                Key::Private(name) => {
                    let number = self.private_name(frame.scope, name)?;
                    (self.key(name), Some(number))
                }
                key => (self.eval_property_key(frame, key)?, None),
            };
            if member.is_static && *key == *text("prototype") {
                return Err(self.type_error("a static member cannot be called `prototype`"));
            }
            let (MemberKind::Method(function)
            | MemberKind::Get(function)
            | MemberKind::Set(function)
            | MemberKind::Field(function)) = &member.kind;
            let made = self.closure(function, frame.scope, &Value::Undefined, key.clone());
            self.set_home(&made, Some(on));
            let Some(made_id) = made.object() else {
                continue;
            };
            if let Some(number) = private {
                let methods = if member.is_static {
                    &mut static_methods
                } else {
                    &mut data.methods
                };
                match &member.kind {
                    MemberKind::Method(_) => methods.push((number, Private::Method(made_id))),
                    MemberKind::Get(_) => add_accessor(methods, number, Some(made_id), None),
                    MemberKind::Set(_) => add_accessor(methods, number, None, Some(made_id)),
                    MemberKind::Field(_) if member.is_static => {
                        statics.push((FieldName::Private(number), made_id));
                    }
                    MemberKind::Field(_) => {
                        data.fields.push((FieldName::Private(number), made_id));
                    }
                }
                continue;
            }
            match &member.kind {
                MemberKind::Method(_) => self.define(on, key, Property::hidden(made)),
                MemberKind::Get(_) | MemberKind::Set(_) => {
                    let (mut get, mut set) = match self.get_own(on, &key).map(|p| p.slot) {
                        Some(Slot::Accessor { get, set }) => (get, set),
                        _ => (None, None),
                    };
                    match member.kind {
                        MemberKind::Get(_) => get = Some(made_id),
                        _ => set = Some(made_id),
                    }
                    let property = Property {
                        slot: Slot::Accessor { get, set },
                        ..Property::hidden(Value::Undefined)
                    };
                    self.define(on, key, property);
                }
                MemberKind::Field(_) if member.is_static => {
                    statics.push((FieldName::Public(key), made_id));
                }
                MemberKind::Field(_) => data.fields.push((FieldName::Public(key), made_id)),
            }
        }
        if let Kind::Closure(closure) = &mut self.object_mut(constructor).kind {
            closure.class = Some(Box::new(data));
        }
        if let Some(name) = &class.name {
            self.initialize(frame, name, value.clone());
        }
        for (number, method) in static_methods {
            self.add_private(constructor, number, method)?;
        }
        self.add_fields(&statics, constructor)?;
        Ok(value)
    }

    /// Gives an object its fields, each value made with the object for `this`.
    fn add_fields(&mut self, fields: &[(FieldName, ObjectId)], to: ObjectId) -> Eval<()> {
        for (name, initial) in fields {
            self.step(1)?;
            self.charge(80);
            let value = self.call(&Value::Object(*initial), Value::Object(to), &[])?;
            match name {
                FieldName::Public(key) => self.define(to, key.clone(), Property::plain(value)),
                FieldName::Private(number) => {
                    self.add_private(to, *number, Private::Field(value))?;
                }
            }
        }
        Ok(())
    }

    /// The fields that `constructor` gives the objects it makes.
    fn init_fields(&mut self, constructor: ObjectId, object: &Value) -> Eval<()> {
        let Kind::Closure(closure) = &self.object(constructor).kind else {
            return Ok(());
        };
        let class = closure.class.as_ref();
        let given = class.map(|c| (c.methods.clone(), c.fields.clone()));
        match (given, object.object()) {
            (Some((methods, fields)), Some(id)) => {
                for (number, method) in methods {
                    self.step(1)?;
                    self.add_private(id, number, method)?;
                }
                self.add_fields(&fields, id)
            }
            _ => Ok(()),
        }
    }

    fn eval_super_call(&mut self, frame: &mut Frame, arguments: &[Item]) -> Eval<Value> {
        let Some((constructor, prototype)) = frame.deriving else {
            return Err(self.error(Thrown::Syntax, "`super()` cannot be called here"));
        };
        let parent = self.object(constructor).proto.map(Value::Object);
        let arguments = self.eval_items(frame, arguments)?;
        let Some(parent) = parent.filter(|p| self.is_constructor(p)) else {
            return Err(self.type_error("the parent is not a constructor"));
        };
        let made = self.construct_for(&parent, &arguments, Some(prototype))?;
        if !matches!(frame.this, Value::Undefined) {
            return Err(self.error(Thrown::Reference, "`super()` was already called"));
        }
        frame.this = made.clone();
        self.init_fields(constructor, &made)?;
        Ok(made)
    }

    /// `super[key]`, with the `this` a call of it gets.
    fn eval_super_member(&mut self, frame: &mut Frame, key: &MemberKey) -> Eval<(Value, Value)> {
        let this = self.this_of(frame)?;
        let key = self.eval_key(frame, key)?;
        let key = self.property_key(&key)?;
        let above = frame.home.and_then(|home| self.object(home).proto);
        let value = match above {
            Some(above) => self.get_from(above, &key, &this)?,
            None => Value::Undefined,
        };
        Ok((value, this))
    }

    fn eval_unary(&mut self, frame: &mut Frame, op: UnaryOp, value: &Expr) -> Eval<Value> {
        Ok(match op {
            UnaryOp::Delete => Value::Boolean(self.eval_delete(frame, value)?),
            UnaryOp::TypeOf => {
                // Asking the type of a name that is not there is not an error.
                if let Expr::Name(name) = value
                    && self.find(frame.scope, name).is_none()
                {
                    let (global, key) = (self.global, self.key(name));
                    if !self.has_property(global, &key) {
                        return Ok(Value::str("undefined"));
                    }
                }
                let value = self.eval(frame, value)?;
                Value::str(self.type_of(&value))
            }
            _ => {
                let value = self.eval(frame, value)?;
                self.unary(op, value)?
            }
        })
    }

    /// A unary operator on a value already found.
    fn unary(&mut self, op: UnaryOp, value: Value) -> Eval<Value> {
        Ok(match op {
            UnaryOp::Not => Value::Boolean(!crate::ops::truth(&value)),
            UnaryOp::Void => Value::Undefined,
            UnaryOp::Minus => Value::Number(-self.to_number(&value)?),
            UnaryOp::Plus => Value::Number(self.to_number(&value)?),
            UnaryOp::BitNot => {
                let number = self.to_number(&value)?;
                Value::Number(f64::from(!crate::ops::to_int32(number)))
            }
            UnaryOp::TypeOf => Value::str(self.type_of(&value)),
            // Needs what it is written on, not a value.
            UnaryOp::Delete => Value::Boolean(true),
        })
    }

    fn eval_delete(&mut self, frame: &mut Frame, target: &Expr) -> Eval<bool> {
        match target {
            Expr::Member {
                object,
                key,
                optional,
            } => {
                let base = self.eval(frame, object)?;
                if *optional && base.is_nullish() {
                    return Err(Abort::ShortCircuit);
                }
                let key = self.eval_key(frame, key)?;
                let key = self.property_key(&key)?;
                let id = self.to_object(&base)?;
                let deleted = self.delete(id, &key);
                if !deleted && frame.strict {
                    let message = format!("cannot delete the property `{}`", lossy(&key));
                    return Err(self.type_error(message));
                }
                Ok(deleted)
            }
            Expr::OptionalChain(inner) => match self.eval_delete(frame, inner) {
                Err(Abort::ShortCircuit) => Ok(true),
                other => other,
            },
            Expr::Name(_) => Ok(false),
            _ => {
                self.eval(frame, target)?;
                Ok(true)
            }
        }
    }

    fn reference(&mut self, frame: &mut Frame, target: &Expr) -> Eval<Reference> {
        match target {
            Expr::Name(name) => Ok(Reference::Name(name.clone())),
            Expr::Member { object, key, .. } => {
                let base = self.eval(frame, object)?;
                if let MemberKey::Private(name) = key {
                    let number = self.private_name(frame.scope, name)?;
                    return Ok(Reference::Private(base, number, name.clone()));
                }
                let key = self.eval_key(frame, key)?;
                Ok(Reference::Member(base, key))
            }
            _ => Err(self.type_error("this cannot be assigned to")),
        }
    }

    fn read(&mut self, frame: &Frame, reference: &Reference) -> Eval<Value> {
        match reference {
            Reference::Name(name) => self.read_name(frame, name),
            Reference::Member(base, key) => self.get_member(base, key),
            Reference::Private(base, number, name) => self.get_private(base, *number, name),
        }
    }

    fn write(&mut self, frame: &Frame, reference: &Reference, value: Value) -> Eval<()> {
        match reference {
            Reference::Name(name) => self.write_name(frame, name, value),
            Reference::Member(base, key) => self.set_member(base, key, value, frame.strict),
            Reference::Private(base, number, name) => self.set_private(base, *number, name, value),
        }
    }

    fn update(
        &mut self,
        frame: &Frame,
        reference: &Reference,
        increment: bool,
        prefix: bool,
    ) -> Eval<Value> {
        let old = self.read(frame, reference)?;
        let old = self.to_number(&old)?;
        let new = if increment { old + 1.0 } else { old - 1.0 };
        self.write(frame, reference, Value::Number(new))?;
        Ok(Value::Number(if prefix { new } else { old }))
    }

    fn eval_assign(
        &mut self,
        frame: &mut Frame,
        op: AssignOp,
        target: &Expr,
        value: &Expr,
    ) -> Eval<Value> {
        let reference = self.reference(frame, target)?;
        let new = match op {
            AssignOp::Set => match &reference {
                Reference::Name(name) => {
                    let key = self.key(name);
                    self.eval_named(frame, value, &key)?
                }
                Reference::Member(..) | Reference::Private(..) => self.eval(frame, value)?,
            },
            AssignOp::Apply(op) => {
                let old = self.read(frame, &reference)?;
                let value = self.eval(frame, value)?;
                self.binary(op, old, value)?
            }
            AssignOp::Logical(op) => {
                let old = self.read(frame, &reference)?;
                if settled(op, &old) {
                    return Ok(old);
                }
                self.eval(frame, value)?
            }
        };
        self.write(frame, &reference, new.clone())?;
        Ok(new)
    }

    /// What is being called, and the `this` it gets: a method is called on the
    /// object it was found on.
    fn callee(&mut self, frame: &mut Frame, callee: &Expr) -> Eval<(Value, Value)> {
        Ok(match callee {
            Expr::Member {
                object,
                key,
                optional,
            } => {
                let base = self.eval(frame, object)?;
                if *optional && base.is_nullish() {
                    return Err(Abort::ShortCircuit);
                }
                (self.member(frame, &base, key)?, base)
            }
            Expr::SuperMember(key) => self.eval_super_member(frame, key)?,
            _ => (self.eval(frame, callee)?, Value::Undefined),
        })
    }

    fn eval_call(
        &mut self,
        frame: &mut Frame,
        callee: &Expr,
        arguments: &[Item],
        optional: bool,
    ) -> Eval<Value> {
        let (function, this) = self.callee(frame, callee)?;
        if optional && function.is_nullish() {
            return Err(Abort::ShortCircuit);
        }
        let arguments = self.eval_items(frame, arguments)?;
        if !self.is_callable(&function) {
            let message = format!("{} is not a function", describe(callee));
            return Err(self.type_error(message));
        }
        self.call(&function, this, &arguments)
    }

    pub(crate) fn is_callable(&self, value: &Value) -> bool {
        value
            .object()
            .is_some_and(|id| self.object(id).is_callable())
    }

    pub(crate) fn is_constructor(&self, value: &Value) -> bool {
        let Some(id) = value.object() else {
            return false;
        };
        match &self.object(id).kind {
            Kind::Closure(closure) => {
                let function = &closure.function;
                closure.class.is_some() || !function.arrow && !function.method && !function.is_async
            }
            Kind::Native(native) => native.construct.is_some(),
            Kind::Bound(bound) => self.is_constructor(&Value::Object(bound.target)),
            _ => false,
        }
    }

    /// Calls a function.
    pub(crate) fn call(
        &mut self,
        function: &Value,
        this: Value,
        arguments: &[Value],
    ) -> Eval<Value> {
        self.step(1)?;
        let Some(id) = function.object() else {
            return Err(self.type_error("this value is not a function"));
        };
        if self.too_deep() {
            return Err(self.range_error("too much recursion"));
        }
        if matches!(&self.object(id).kind, Kind::Closure(c) if c.class.is_some()) {
            return Err(self.type_error("a class can only be used with `new`"));
        }
        let line = self.line;
        self.calls += 1;
        let result = match &self.object(id).kind {
            Kind::Closure(_) => self.call_closure(id, this, arguments),
            Kind::Native(native) => (native.call)(self, this, arguments),
            Kind::Bound(bound) => {
                let target = Value::Object(bound.target);
                let this = bound.this.clone();
                let mut all = bound.arguments.clone();
                all.extend_from_slice(arguments);
                self.spend(all.len() as u64);
                self.call(&target, this, &all)
            }
            _ => Err(self.type_error("this value is not a function")),
        };
        self.calls -= 1;
        if result.is_ok() {
            self.line = line;
        }
        result
    }

    /// `new`.
    pub(crate) fn construct(&mut self, function: &Value, arguments: &[Value]) -> Eval<Value> {
        self.construct_for(function, arguments, None)
    }

    /// Constructs, giving the object `prototype` if a class further down asked
    /// for that with `super()`.
    fn construct_for(
        &mut self,
        function: &Value,
        arguments: &[Value],
        prototype: Option<ObjectId>,
    ) -> Eval<Value> {
        self.step(1)?;
        let Some(id) = function.object().filter(|_| self.is_constructor(function)) else {
            return Err(self.type_error("this value is not a constructor"));
        };
        if self.too_deep() {
            return Err(self.range_error("too much recursion"));
        }
        let line = self.line;
        self.calls += 1;
        let made = match &self.object(id).kind {
            Kind::Native(native) => match native.construct {
                Some(construct) => construct(self, Value::Undefined, arguments).inspect(|made| {
                    if let (Some(prototype), Some(made)) = (prototype, made.object()) {
                        self.object_mut(made).proto = Some(prototype);
                    }
                }),
                None => Err(self.type_error("this value is not a constructor")),
            },
            Kind::Bound(bound) => {
                let target = Value::Object(bound.target);
                let mut all = bound.arguments.clone();
                all.extend_from_slice(arguments);
                self.spend(all.len() as u64);
                self.construct_for(&target, &all, prototype)
            }
            _ => self.construct_closure(id, arguments, prototype),
        };
        self.calls -= 1;
        if made.is_ok() {
            self.line = line;
        }
        made
    }

    fn construct_closure(
        &mut self,
        id: ObjectId,
        arguments: &[Value],
        prototype: Option<ObjectId>,
    ) -> Eval<Value> {
        let derived = match &self.object(id).kind {
            Kind::Closure(closure) => closure.class.as_ref().is_some_and(|c| c.derived),
            _ => false,
        };
        let prototype = match prototype {
            Some(prototype) => prototype,
            None => {
                let own = self.get(id, &text("prototype"))?;
                own.object().unwrap_or(self.protos.object)
            }
        };
        if derived {
            // The object is the parent's to make, when `super()` is called.
            let deriving = Some((id, prototype));
            let (function, mut frame) = self.open_closure(id, Value::Undefined, deriving)?;
            let result = self.run_body(&mut frame, &function, arguments);
            self.release(frame.variables.unwrap_or(ROOT));
            return match (result?, frame.this) {
                (Value::Object(returned), _) => Ok(Value::Object(returned)),
                (_, Value::Object(this)) => Ok(Value::Object(this)),
                _ => Err(self.error(Thrown::Reference, "`super()` was never called")),
            };
        }
        let made = Value::Object(self.alloc(Object::new(Some(prototype), Kind::Plain)));
        self.init_fields(id, &made)?;
        let (function, mut frame) = self.open_closure(id, made.clone(), None)?;
        let result = self.run_body(&mut frame, &function, arguments);
        self.release(frame.variables.unwrap_or(ROOT));
        let returned = result?;
        Ok(match returned {
            Value::Object(_) => returned,
            _ => made,
        })
    }

    fn call_closure(&mut self, id: ObjectId, this: Value, arguments: &[Value]) -> Eval<Value> {
        let (function, mut frame) = self.open_closure(id, this, None)?;
        if function.is_async {
            return self.start_async(function, frame, arguments);
        }
        let result = self.run_body(&mut frame, &function, arguments);
        self.release(frame.variables.unwrap_or(ROOT));
        result
    }

    /// The function of a closure and a frame to run it in. `deriving` is given
    /// when a class is making an object, and only then may it be called.
    #[inline(never)]
    fn open_closure(
        &mut self,
        id: ObjectId,
        this: Value,
        deriving: Option<(ObjectId, ObjectId)>,
    ) -> Eval<(Arc<Function>, Frame)> {
        let Kind::Closure(closure) = &self.object(id).kind else {
            return Err(self.type_error("this value is not a function"));
        };
        let function = closure.function.clone();
        let parent = closure.scope;
        let home = closure.home;
        let this = if function.arrow {
            closure.this.clone()
        } else if function.strict {
            this
        } else {
            match this {
                Value::Undefined | Value::Null => Value::Object(self.global),
                Value::Object(_) => this,
                primitive => Value::Object(self.to_object(&primitive)?),
            }
        };
        let scope = self.new_scope(parent);
        let frame = Frame {
            scope,
            variables: Some(scope),
            this,
            strict: function.strict,
            home,
            deriving,
        };
        Ok((function, frame))
    }

    #[inline(never)]
    fn bind_parameters(
        &mut self,
        frame: &mut Frame,
        function: &Function,
        arguments: &[Value],
    ) -> Eval<()> {
        if function.uses_arguments {
            let object = self.arguments_object(arguments);
            let name: Name = "arguments".into();
            self.scope_mut(frame.scope)
                .declare(&name, Some(object), Access::Changeable);
        }
        // A default may not use a parameter that comes after it.
        for parameter in &function.parameters {
            self.declare_names(frame.scope, &parameter.pattern, Access::Changeable);
        }
        for (at, parameter) in function.parameters.iter().enumerate() {
            let value = arguments.get(at).cloned().unwrap_or(Value::Undefined);
            self.bind_element(frame, parameter, value, Give::First)?;
        }
        if let Some(rest) = &function.rest {
            let after = arguments.iter().skip(function.parameters.len());
            let elements = after.cloned().map(Some).collect();
            let array = Value::Object(self.array(elements));
            self.declare_names(frame.scope, rest, Access::Changeable);
            self.bind(frame, rest, array, Give::First)?;
        }
        Ok(())
    }

    fn run_body(
        &mut self,
        frame: &mut Frame,
        function: &Function,
        arguments: &[Value],
    ) -> Eval<Value> {
        self.prepare_body(frame, function, arguments)?;
        match self.exec_list(frame, &function.body)? {
            Flow::Return(value) => Ok(value),
            _ => Ok(Value::Undefined),
        }
    }

    fn prepare_body(
        &mut self,
        frame: &mut Frame,
        function: &Function,
        arguments: &[Value],
    ) -> Eval<()> {
        self.bind_parameters(frame, function, arguments)?;
        for name in &function.vars {
            if self.scope(frame.scope).position(name).is_none() {
                self.scope_mut(frame.scope).declare(
                    name,
                    Some(Value::Undefined),
                    Access::Changeable,
                );
            }
        }
        self.hoist(frame, &function.body);
        Ok(())
    }

    fn arguments_object(&mut self, arguments: &[Value]) -> Value {
        let proto = Some(self.protos.object);
        let id = self.alloc(Object::new(proto, Kind::Arguments));
        for (at, value) in arguments.iter().enumerate() {
            self.charge(80);
            self.define(id, text(&at.to_string()), Property::plain(value.clone()));
        }
        let length = Value::Number(arguments.len() as f64);
        self.define(id, text("length"), Property::hidden(length));
        Value::Object(id)
    }
}

/// Adds a getter or a setter to those of a class, joining it to the other of
/// its name.
fn add_accessor(
    methods: &mut Vec<(u32, Private)>,
    number: u32,
    get: Option<ObjectId>,
    set: Option<ObjectId>,
) {
    for (name, private) in methods.iter_mut() {
        if *name == number
            && let Private::Accessor {
                get: old_get,
                set: old_set,
            } = private
        {
            *old_get = get.or(*old_get);
            *old_set = set.or(*old_set);
            return;
        }
    }
    methods.push((number, Private::Accessor { get, set }));
}

fn access_of(kind: DeclKind) -> Access {
    match kind {
        DeclKind::Const => Access::Constant,
        _ => Access::Changeable,
    }
}

/// Whether the left side of a logical operator is the answer.
fn settled(op: LogicalOp, left: &Value) -> bool {
    match op {
        LogicalOp::And => !crate::ops::truth(left),
        LogicalOp::Or => crate::ops::truth(left),
        LogicalOp::Coalesce => !left.is_nullish(),
    }
}
