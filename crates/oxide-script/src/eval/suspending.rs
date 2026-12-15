//! Running the body of an `async` function, which can stop at an `await` and
//! carry on later.
//!
//! The rest of the interpreter walks the tree on the Rust stack, which cannot
//! be set aside. Here the walk is written as Rust futures, so the compiler
//! keeps what is under way on the heap. Only what has an `await` inside it is
//! run here; everything else is handed to the ordinary walk, and both do their
//! work through the same methods.
//!
//! The realm is not shared with a waiting function. It is moved into the
//! function while it runs and moved out again when it stops, a swap each way.

use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    task::{Context, Poll, Waker},
};

use super::{
    Abort, Eval, Flow, Frame, Give, Reference, access_of, after_body, declares, describe,
    sets_proto, settled,
};
use crate::{
    ast::*,
    builtins::Reaction,
    realm::{Interp, ROOT},
    value::{Access, ObjectId, Value},
};

/// What passes between a waiting function and whoever carries it on.
struct Exchange {
    /// The realm, while it is on its way in or out.
    interp: Interp,
    /// What the `await` gives, or what it throws.
    input: Option<Result<Value, Value>>,
    /// What is being waited for.
    awaited: Option<Value>,
    /// Set when a limit was reached.
    stopped: Option<Abort>,
}

fn lock(exchange: &Mutex<Exchange>) -> MutexGuard<'_, Exchange> {
    // There is one thread at a time, so no one waits.
    exchange.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A call of an `async` function that has not finished.
pub(crate) struct Coroutine {
    exchange: Arc<Mutex<Exchange>>,
    body: Pin<Box<dyn Future<Output = ()> + Send>>,
}

impl std::fmt::Debug for Coroutine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Coroutine")
    }
}

/// What the running body works with.
struct Running {
    interp: Interp,
    exchange: Arc<Mutex<Exchange>>,
    /// Which statements and expressions have an `await` in them, by where they
    /// are.
    statements: HashMap<usize, bool>,
    expressions: HashMap<usize, bool>,
}

impl Running {
    /// Swaps the realm with the one on its way.
    fn trade(&mut self) {
        std::mem::swap(&mut self.interp, &mut lock(&self.exchange).interp);
    }
}

/// Pending once, and then done.
struct Pause(bool);

impl Future for Pause {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        if std::mem::replace(&mut self.0, true) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

type Later<'a, T> = Pin<Box<dyn Future<Output = Eval<T>> + Send + 'a>>;

fn now<'a, T: Send + 'a>(done: Eval<T>) -> Later<'a, T> {
    Box::pin(std::future::ready(done))
}

/// Stops until `value` has settled.
async fn wait(running: &mut Running, value: Value) -> Eval<Value> {
    let line = running.interp.line;
    lock(&running.exchange).awaited = Some(value);
    running.trade();
    Pause(false).await;
    running.trade();
    running.interp.line = line;
    match lock(&running.exchange).input.take() {
        Some(Ok(value)) => Ok(value),
        Some(Err(thrown)) => Err(Abort::Throw(thrown, line)),
        None => Ok(Value::Undefined),
    }
}

/// The whole of one call.
async fn call(
    mut running: Running,
    function: Arc<Function>,
    mut frame: Frame,
    arguments: Vec<Value>,
    promise: ObjectId,
) {
    running.trade();
    let ran = body(&mut running, &function, &mut frame, &arguments).await;
    let interp = &mut running.interp;
    interp.release(frame.variables.unwrap_or(ROOT));
    let ended = match ran {
        Ok(value) => interp.resolve_promise(promise, value),
        Err(Abort::Throw(thrown, _)) => {
            interp.settle(promise, thrown, true);
            Ok(())
        }
        Err(other) => Err(other),
    };
    if let Err(stopped) = ended {
        lock(&running.exchange).stopped = Some(stopped);
    }
    running.trade();
}

async fn body(
    running: &mut Running,
    function: &Function,
    frame: &mut Frame,
    arguments: &[Value],
) -> Eval<Value> {
    running.interp.prepare_body(frame, function, arguments)?;
    match list(running, frame, &function.body).await? {
        Flow::Return(value) => Ok(value),
        _ => Ok(Value::Undefined),
    }
}

impl Interp {
    /// Calls an `async` function: it runs until it first has to wait, and what
    /// is returned is the promise of its result.
    pub(super) fn start_async(
        &mut self,
        function: Arc<Function>,
        frame: Frame,
        arguments: &[Value],
    ) -> Eval<Value> {
        let promise = self.new_promise();
        let exchange = Arc::new(Mutex::new(Exchange {
            interp: Interp::blank(self.limits),
            input: None,
            awaited: None,
            stopped: None,
        }));
        let running = Running {
            interp: Interp::blank(self.limits),
            exchange: exchange.clone(),
            statements: HashMap::new(),
            expressions: HashMap::new(),
        };
        let body = Box::pin(call(running, function, frame, arguments.to_vec(), promise));
        let coroutine = Box::new(Coroutine { exchange, body });
        self.resume(coroutine, Ok(Value::Undefined))?;
        Ok(Value::Object(promise))
    }

    /// Runs a call until it finishes or has to wait again.
    pub(crate) fn resume(
        &mut self,
        mut coroutine: Box<Coroutine>,
        input: Result<Value, Value>,
    ) -> Eval<()> {
        // Statements in a function do not set what a script came to.
        self.calls += 1;
        {
            let mut exchange = lock(&coroutine.exchange);
            exchange.input = Some(input);
            std::mem::swap(self, &mut exchange.interp);
        }
        let mut context = Context::from_waker(Waker::noop());
        let ran = coroutine.body.as_mut().poll(&mut context);
        let (awaited, stopped) = {
            let mut exchange = lock(&coroutine.exchange);
            std::mem::swap(self, &mut exchange.interp);
            (exchange.awaited.take(), exchange.stopped.take())
        };
        self.calls = self.calls.saturating_sub(1);
        if let Some(stopped) = stopped {
            return Err(stopped);
        }
        if ran.is_ready() {
            return Ok(());
        }
        match self.promise_resolve(awaited.unwrap_or(Value::Undefined)) {
            Ok(promise) => {
                self.react(promise, Reaction::Resume(coroutine));
                Ok(())
            }
            Err(Abort::Throw(thrown, _)) => self.resume(coroutine, Err(thrown)),
            Err(other) => Err(other),
        }
    }
}

// Which parts wait.

fn at<T>(node: &T) -> usize {
    std::ptr::from_ref(node) as usize
}

fn key_awaits(running: &mut Running, key: &Key) -> bool {
    match key {
        Key::Fixed(_) | Key::Private(_) => false,
        Key::Computed(expr) => expr_awaits(running, expr),
    }
}

fn member_awaits(running: &mut Running, key: &MemberKey) -> bool {
    match key {
        MemberKey::Name(_) | MemberKey::Private(_) => false,
        MemberKey::Computed(expr) => expr_awaits(running, expr),
    }
}

fn items_await(running: &mut Running, items: &[Item]) -> bool {
    items.iter().any(|item| expr_awaits(running, &item.value))
}

fn expr_awaits(running: &mut Running, expr: &Expr) -> bool {
    if let Some(&known) = running.expressions.get(&at(expr)) {
        return known;
    }
    let found = match expr {
        Expr::Await(_) => true,
        // A function's body waits for itself, and the parser keeps `await` out
        // of the rest of these.
        Expr::Number(_)
        | Expr::String(_)
        | Expr::Boolean(_)
        | Expr::Null
        | Expr::This
        | Expr::Name(_)
        | Expr::RegExp { .. }
        | Expr::Function(_)
        | Expr::Class(_)
        | Expr::SuperCall(_)
        | Expr::SuperMember(_)
        | Expr::ImportMeta => false,
        Expr::Import(specifier) => expr_awaits(running, specifier),
        Expr::PrivateIn { object, .. } => expr_awaits(running, object),
        Expr::TaggedTemplate { tag, values, .. } => {
            expr_awaits(running, tag) || values.iter().any(|e| expr_awaits(running, e))
        }
        Expr::Template { values, .. } => values.iter().any(|e| expr_awaits(running, e)),
        Expr::Array(items) => items
            .iter()
            .flatten()
            .any(|item| expr_awaits(running, &item.value)),
        Expr::Object(properties) => properties.iter().any(|property| match property {
            Property::Pair { key, value } => {
                key_awaits(running, key) || expr_awaits(running, value)
            }
            Property::Accessor { key, .. } => key_awaits(running, key),
            Property::Spread(value) | Property::Default { value, .. } => {
                expr_awaits(running, value)
            }
        }),
        Expr::Unary { value, .. } => expr_awaits(running, value),
        Expr::Update { target, .. } => expr_awaits(running, target),
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
            expr_awaits(running, left) || expr_awaits(running, right)
        }
        Expr::Assign { target, value, .. } => {
            expr_awaits(running, target) || expr_awaits(running, value)
        }
        Expr::Conditional { test, then, other } => {
            expr_awaits(running, test) || expr_awaits(running, then) || expr_awaits(running, other)
        }
        Expr::Call {
            callee, arguments, ..
        }
        | Expr::New { callee, arguments } => {
            expr_awaits(running, callee) || items_await(running, arguments)
        }
        Expr::Member { object, key, .. } => {
            expr_awaits(running, object) || member_awaits(running, key)
        }
        Expr::OptionalChain(inner) => expr_awaits(running, inner),
        Expr::Destructure { value, .. } => expr_awaits(running, value),
        Expr::Sequence(list) => list.iter().any(|e| expr_awaits(running, e)),
    };
    running.expressions.insert(at(expr), found);
    found
}

fn any_awaits(running: &mut Running, body: &[Stmt]) -> bool {
    body.iter().any(|s| stmt_awaits(running, s))
}

fn stmt_awaits(running: &mut Running, statement: &Stmt) -> bool {
    if let Some(&known) = running.statements.get(&at(statement)) {
        return known;
    }
    let found = match &statement.kind {
        StmtKind::Expr(expr)
        | StmtKind::Throw(expr)
        | StmtKind::Return(Some(expr))
        | StmtKind::ExportDefault(expr) => expr_awaits(running, expr),
        StmtKind::Declare(_, list) => list
            .iter()
            .filter_map(|d| d.value.as_ref())
            .any(|e| expr_awaits(running, e)),
        StmtKind::If { test, then, other } => {
            expr_awaits(running, test)
                || stmt_awaits(running, then)
                || other.as_ref().is_some_and(|s| stmt_awaits(running, s))
        }
        StmtKind::For {
            init,
            test,
            update,
            body,
        } => {
            init.as_ref().is_some_and(|s| stmt_awaits(running, s))
                || test.as_ref().is_some_and(|e| expr_awaits(running, e))
                || update.as_ref().is_some_and(|e| expr_awaits(running, e))
                || stmt_awaits(running, body)
        }
        StmtKind::ForEach { object, body, .. } => {
            expr_awaits(running, object) || stmt_awaits(running, body)
        }
        StmtKind::While { test, body } | StmtKind::DoWhile { body, test } => {
            expr_awaits(running, test) || stmt_awaits(running, body)
        }
        StmtKind::Labelled { body, .. } => stmt_awaits(running, body),
        StmtKind::Try {
            block,
            handler,
            finalizer,
        } => {
            any_awaits(running, block)
                || handler
                    .as_ref()
                    .is_some_and(|c| any_awaits(running, &c.body))
                || finalizer.as_ref().is_some_and(|f| any_awaits(running, f))
        }
        StmtKind::Switch { value, cases } => {
            expr_awaits(running, value)
                || cases.iter().any(|case| {
                    case.test.as_ref().is_some_and(|e| expr_awaits(running, e))
                        || any_awaits(running, &case.body)
                })
        }
        StmtKind::Block(body) => any_awaits(running, body),
        StmtKind::Function(_)
        | StmtKind::Class(_)
        | StmtKind::Return(None)
        | StmtKind::Break(_)
        | StmtKind::Continue(_)
        | StmtKind::Empty => false,
    };
    running.statements.insert(at(statement), found);
    found
}

// Statements. Each follows its namesake in the ordinary walk.

async fn list(running: &mut Running, frame: &mut Frame, body: &[Stmt]) -> Eval<Flow> {
    for statement in body {
        match exec(running, frame, statement).await? {
            Flow::Normal => {}
            other => return Ok(other),
        }
    }
    Ok(Flow::Normal)
}

async fn block(running: &mut Running, frame: &mut Frame, body: &[Stmt]) -> Eval<Flow> {
    if !declares(body) {
        return list(running, frame, body).await;
    }
    let outside = running.interp.enter(frame);
    running.interp.hoist(frame, body);
    let ran = list(running, frame, body).await;
    running.interp.leave(frame, outside);
    ran
}

fn exec<'a>(
    running: &'a mut Running,
    frame: &'a mut Frame,
    statement: &'a Stmt,
) -> Later<'a, Flow> {
    if !stmt_awaits(running, statement) {
        return now(running.interp.exec(frame, statement));
    }
    Box::pin(async move {
        running.interp.line = statement.line;
        running.interp.step(1)?;
        match &statement.kind {
            StmtKind::Expr(expr) => drop(eval(running, frame, expr).await?),
            StmtKind::Declare(kind, declarators) => {
                for declarator in declarators {
                    let value = match &declarator.value {
                        None => None,
                        Some(expr) => Some(match &declarator.pattern {
                            Pattern::Name(name) => {
                                let name = running.interp.key(name);
                                eval_named(running, frame, expr, &name).await?
                            }
                            _ => eval(running, frame, expr).await?,
                        }),
                    };
                    running
                        .interp
                        .declare_value(frame, *kind, &declarator.pattern, value)?;
                }
            }
            StmtKind::Return(Some(expr)) => {
                return Ok(Flow::Return(eval(running, frame, expr).await?));
            }
            StmtKind::If { test, then, other } => {
                if truth(running, frame, test).await? {
                    return exec(running, frame, then).await;
                } else if let Some(other) = other {
                    return exec(running, frame, other).await;
                }
            }
            StmtKind::For { .. }
            | StmtKind::ForEach { .. }
            | StmtKind::While { .. }
            | StmtKind::DoWhile { .. } => return repeat(running, frame, statement, &[]).await,
            StmtKind::Labelled { .. } => return labelled(running, frame, statement).await,
            StmtKind::Throw(value) => {
                let value = eval(running, frame, value).await?;
                return Err(Abort::Throw(value, statement.line));
            }
            StmtKind::Try {
                block,
                handler,
                finalizer,
            } => {
                let parts = (handler.as_ref(), finalizer.as_deref());
                return attempt(running, frame, block, parts).await;
            }
            StmtKind::Switch { value, cases } => {
                return switch(running, frame, value, cases).await;
            }
            StmtKind::Block(body) => return block(running, frame, body).await,
            // None of these can wait.
            _ => return running.interp.exec(frame, statement),
        }
        Ok(Flow::Normal)
    })
}

async fn labelled(running: &mut Running, frame: &mut Frame, statement: &Stmt) -> Eval<Flow> {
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
        | StmtKind::DoWhile { .. } => repeat(running, frame, inner, &labels).await?,
        _ => exec(running, frame, inner).await?,
    };
    Ok(match flow {
        Flow::Break(Some(label)) if labels.contains(&label) => Flow::Normal,
        other => other,
    })
}

async fn repeat(
    running: &mut Running,
    frame: &mut Frame,
    statement: &Stmt,
    labels: &[Name],
) -> Eval<Flow> {
    running.interp.line = statement.line;
    match &statement.kind {
        StmtKind::While { test, body } => {
            while truth(running, frame, test).await? {
                running.interp.step(1)?;
                let flow = exec(running, frame, body).await?;
                if let Some(flow) = after_body(flow, labels) {
                    return Ok(flow);
                }
                running.interp.line = statement.line;
            }
        }
        StmtKind::DoWhile { body, test } => loop {
            running.interp.step(1)?;
            let flow = exec(running, frame, body).await?;
            if let Some(flow) = after_body(flow, labels) {
                return Ok(flow);
            }
            running.interp.line = statement.line;
            if !truth(running, frame, test).await? {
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
                running.interp.enter(frame);
                if let Some(init) = init {
                    running.interp.hoist(frame, std::slice::from_ref(init));
                }
            }
            let head = (init.as_deref(), test.as_ref(), update.as_ref());
            let how = (labels, lexical, statement.line);
            let ran = counted(running, frame, head, body, how).await;
            if lexical {
                running.interp.leave(frame, outside);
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
            let object = eval(running, frame, object).await?;
            let lexical = matches!(declared, Some(DeclKind::Let | DeclKind::Const));
            let each = (*declared, target, &**body);
            if *of {
                let mut it = running.interp.iterate(&object)?;
                while let Some(value) = running.interp.advance(&mut it)? {
                    let flow = match turn(running, frame, each, value, lexical).await {
                        Ok(flow) => flow,
                        Err(error) => {
                            running.interp.close_after(&mut it, &error);
                            return Err(error);
                        }
                    };
                    if let Some(flow) = after_body(flow, labels) {
                        running.interp.close_iteration(&mut it)?;
                        return Ok(flow);
                    }
                }
                return Ok(Flow::Normal);
            }
            let Value::Object(id) = object else {
                return Ok(Flow::Normal);
            };
            for key in running.interp.enumerable_keys(id)? {
                if !running.interp.has_property(id, &key) {
                    continue;
                }
                let flow = turn(running, frame, each, Value::String(key), lexical).await?;
                if let Some(flow) = after_body(flow, labels) {
                    return Ok(flow);
                }
            }
        }
        _ => return exec(running, frame, statement).await,
    }
    Ok(Flow::Normal)
}

/// `for (init; test; update)`.
async fn counted(
    running: &mut Running,
    frame: &mut Frame,
    (init, test, update): (Option<&Stmt>, Option<&Expr>, Option<&Expr>),
    body: &Stmt,
    (labels, lexical, line): (&[Name], bool, u32),
) -> Eval<Flow> {
    if let Some(init) = init {
        match &init.kind {
            StmtKind::Expr(expr) => drop(eval(running, frame, expr).await?),
            _ => drop(exec(running, frame, init).await?),
        }
    }
    loop {
        running.interp.line = line;
        running.interp.step(1)?;
        if let Some(test) = test
            && !truth(running, frame, test).await?
        {
            return Ok(Flow::Normal);
        }
        let flow = exec(running, frame, body).await?;
        if let Some(flow) = after_body(flow, labels) {
            return Ok(flow);
        }
        if lexical {
            running.interp.next_turn(frame);
        }
        running.interp.line = line;
        if let Some(update) = update {
            eval(running, frame, update).await?;
        }
    }
}

/// One turn of a `for … in` or `for … of`.
async fn turn(
    running: &mut Running,
    frame: &mut Frame,
    (declared, target, body): (Option<DeclKind>, &Pattern, &Stmt),
    value: Value,
    lexical: bool,
) -> Eval<Flow> {
    running.interp.step(1)?;
    if lexical && let Some(kind) = declared {
        let outside = running.interp.enter(frame);
        running
            .interp
            .declare_names(frame.scope, target, access_of(kind));
        let ran = match running.interp.bind(frame, target, value, Give::First) {
            Ok(()) => exec(running, frame, body).await,
            Err(error) => Err(error),
        };
        running.interp.leave(frame, outside);
        return ran;
    }
    running.interp.bind(frame, target, value, Give::Assign)?;
    exec(running, frame, body).await
}

/// `try`.
async fn attempt(
    running: &mut Running,
    frame: &mut Frame,
    tried: &[Stmt],
    (handler, finalizer): (Option<&Catch>, Option<&[Stmt]>),
) -> Eval<Flow> {
    let calls = running.interp.calls;
    let mut ran = block(running, frame, tried).await;
    if let (Err(Abort::Throw(value, _)), Some(handler)) = (&ran, handler) {
        let value = value.clone();
        running.interp.calls = calls;
        let outside = running.interp.enter(frame);
        ran = caught(running, frame, handler, value).await;
        running.interp.leave(frame, outside);
    }
    if let Some(finalizer) = finalizer
        && !matches!(ran, Err(Abort::Stop(..)))
    {
        match block(running, frame, finalizer).await? {
            Flow::Normal => {}
            other => return Ok(other),
        }
    }
    ran
}

async fn caught(
    running: &mut Running,
    frame: &mut Frame,
    handler: &Catch,
    thrown: Value,
) -> Eval<Flow> {
    if let Some(parameter) = &handler.parameter {
        running
            .interp
            .declare_names(frame.scope, parameter, Access::Changeable);
        running.interp.bind(frame, parameter, thrown, Give::First)?;
    }
    block(running, frame, &handler.body).await
}

async fn switch(
    running: &mut Running,
    frame: &mut Frame,
    value: &Expr,
    cases: &[Case],
) -> Eval<Flow> {
    let value = eval(running, frame, value).await?;
    let scoped = cases.iter().any(|case| declares(&case.body));
    let outside = frame.scope;
    if scoped {
        running.interp.enter(frame);
        for case in cases {
            running.interp.hoist(frame, &case.body);
        }
    }
    let ran = chosen(running, frame, &value, cases).await;
    if scoped {
        running.interp.leave(frame, outside);
    }
    ran
}

async fn chosen(
    running: &mut Running,
    frame: &mut Frame,
    value: &Value,
    cases: &[Case],
) -> Eval<Flow> {
    let mut start = None;
    for (place, case) in cases.iter().enumerate() {
        let Some(test) = &case.test else {
            continue;
        };
        let test = eval(running, frame, test).await?;
        running.interp.weigh(&test)?;
        if crate::ops::strict_equals(value, &test) {
            start = Some(place);
            break;
        }
    }
    let start = start.or_else(|| cases.iter().position(|case| case.test.is_none()));
    for case in &cases[start.unwrap_or(cases.len())..] {
        match list(running, frame, &case.body).await? {
            Flow::Normal => {}
            Flow::Break(None) => break,
            other => return Ok(other),
        }
    }
    Ok(Flow::Normal)
}

// Expressions.

async fn truth(running: &mut Running, frame: &mut Frame, expr: &Expr) -> Eval<bool> {
    let value = eval(running, frame, expr).await?;
    Ok(crate::ops::truth(&value))
}

/// What is being given a name. A function that would take it cannot wait.
async fn eval_named(
    running: &mut Running,
    frame: &mut Frame,
    expr: &Expr,
    name: &Text,
) -> Eval<Value> {
    if expr_awaits(running, expr) {
        eval(running, frame, expr).await
    } else {
        running.interp.eval_named(frame, expr, name)
    }
}

async fn property_key(running: &mut Running, frame: &mut Frame, key: &Key) -> Eval<Text> {
    match key {
        Key::Fixed(key) => Ok(key.clone()),
        Key::Computed(expr) => {
            let value = eval(running, frame, expr).await?;
            running.interp.property_key(&value)
        }
        // Only a class has these, and its keys cannot wait.
        Key::Private(_) => running.interp.eval_property_key(frame, key),
    }
}

async fn member_key(running: &mut Running, frame: &mut Frame, key: &MemberKey) -> Eval<Value> {
    match key {
        MemberKey::Name(name) => Ok(Value::String(name.clone())),
        MemberKey::Computed(expr) => eval(running, frame, expr).await,
        MemberKey::Private(_) => running.interp.eval_key(frame, key),
    }
}

async fn member(
    running: &mut Running,
    frame: &mut Frame,
    base: &Value,
    key: &MemberKey,
) -> Eval<Value> {
    if let MemberKey::Private(_) = key {
        return running.interp.member(frame, base, key);
    }
    let key = member_key(running, frame, key).await?;
    running.interp.get_member(base, &key)
}

/// What is being called, and the `this` it gets.
async fn callee(running: &mut Running, frame: &mut Frame, callee: &Expr) -> Eval<(Value, Value)> {
    Ok(match callee {
        Expr::Member {
            object,
            key,
            optional,
        } => {
            let base = eval(running, frame, object).await?;
            if *optional && base.is_nullish() {
                return Err(Abort::ShortCircuit);
            }
            (member(running, frame, &base, key).await?, base)
        }
        Expr::SuperMember(key) => running.interp.eval_super_member(frame, key)?,
        _ => (eval(running, frame, callee).await?, Value::Undefined),
    })
}

async fn items(running: &mut Running, frame: &mut Frame, list: &[Item]) -> Eval<Vec<Value>> {
    let mut values = Vec::with_capacity(list.len());
    for item in list {
        let value = eval(running, frame, &item.value).await?;
        if item.spread {
            running.interp.spread_into(&value, &mut values)?;
            running.interp.check_elements(values.len())?;
        } else {
            values.push(value);
        }
    }
    Ok(values)
}

async fn reference(running: &mut Running, frame: &mut Frame, target: &Expr) -> Eval<Reference> {
    match target {
        Expr::Member { object, key, .. } => {
            let base = eval(running, frame, object).await?;
            if let MemberKey::Private(name) = key {
                let number = running.interp.private_name(frame.scope, name)?;
                return Ok(Reference::Private(base, number, name.clone()));
            }
            let key = member_key(running, frame, key).await?;
            Ok(Reference::Member(base, key))
        }
        _ => running.interp.reference(frame, target),
    }
}

fn eval<'a>(running: &'a mut Running, frame: &'a mut Frame, expr: &'a Expr) -> Later<'a, Value> {
    if !expr_awaits(running, expr) {
        return now(running.interp.eval(frame, expr));
    }
    Box::pin(async move {
        running.interp.step(1)?;
        Ok(match expr {
            Expr::Await(value) => {
                let value = eval(running, frame, value).await?;
                wait(running, value).await?
            }
            Expr::Template { pieces, values } => {
                let mut units = Vec::new();
                for (place, piece) in pieces.iter().enumerate() {
                    units.extend_from_slice(piece);
                    if let Some(expr) = values.get(place) {
                        let value = eval(running, frame, expr).await?;
                        units.extend_from_slice(&running.interp.to_string(&value)?);
                    }
                    running.interp.check_length(units.len())?;
                }
                running.interp.string_value(units)?
            }
            Expr::Array(list) => {
                let mut elements = Vec::with_capacity(list.len());
                for item in list {
                    match item {
                        None => elements.push(None),
                        Some(Item { value, spread }) => {
                            let value = eval(running, frame, value).await?;
                            if *spread {
                                let mut spread = Vec::new();
                                running.interp.spread_into(&value, &mut spread)?;
                                elements.extend(spread.into_iter().map(Some));
                            } else {
                                elements.push(Some(value));
                            }
                        }
                    }
                    running.interp.check_elements(elements.len())?;
                }
                Value::Object(running.interp.array(elements))
            }
            Expr::Object(properties) => object(running, frame, properties).await?,
            Expr::Unary { op, value } => {
                let value = eval(running, frame, value).await?;
                running.interp.unary(*op, value)?
            }
            Expr::Update {
                increment,
                prefix,
                target,
            } => {
                let reference = reference(running, frame, target).await?;
                running
                    .interp
                    .update(frame, &reference, *increment, *prefix)?
            }
            Expr::Binary { op, left, right } => {
                let left = eval(running, frame, left).await?;
                let right = eval(running, frame, right).await?;
                running.interp.binary(*op, left, right)?
            }
            Expr::Logical { op, left, right } => {
                let left = eval(running, frame, left).await?;
                if settled(*op, &left) {
                    left
                } else {
                    eval(running, frame, right).await?
                }
            }
            Expr::Assign { op, target, value } => {
                assign(running, frame, *op, target, value).await?
            }
            Expr::Conditional { test, then, other } => {
                if truth(running, frame, test).await? {
                    eval(running, frame, then).await?
                } else {
                    eval(running, frame, other).await?
                }
            }
            Expr::Call {
                callee,
                arguments,
                optional,
            } => invoke(running, frame, callee, arguments, *optional).await?,
            Expr::New { callee, arguments } => {
                let function = eval(running, frame, callee).await?;
                let arguments = items(running, frame, arguments).await?;
                if !running.interp.is_constructor(&function) {
                    let message = format!("{} is not a constructor", describe(callee));
                    return Err(running.interp.type_error(message));
                }
                running.interp.construct(&function, &arguments)?
            }
            Expr::Member {
                object,
                key,
                optional,
            } => {
                let base = eval(running, frame, object).await?;
                if *optional && base.is_nullish() {
                    return Err(Abort::ShortCircuit);
                }
                member(running, frame, &base, key).await?
            }
            Expr::OptionalChain(inner) => match eval(running, frame, inner).await {
                Err(Abort::ShortCircuit) => Value::Undefined,
                other => other?,
            },
            Expr::Destructure { pattern, value } => {
                let value = eval(running, frame, value).await?;
                running
                    .interp
                    .bind(frame, pattern, value.clone(), Give::Assign)?;
                value
            }
            Expr::Sequence(list) => {
                let mut last = Value::Undefined;
                for expr in list {
                    last = eval(running, frame, expr).await?;
                }
                last
            }
            Expr::PrivateIn { name, object } => {
                let object = eval(running, frame, object).await?;
                Value::Boolean(running.interp.has_private(frame.scope, name, &object)?)
            }
            Expr::TaggedTemplate {
                tag,
                strings,
                values,
            } => {
                let (function, this) = callee(running, frame, tag).await?;
                let mut arguments = vec![running.interp.template_object(strings)];
                for value in values {
                    arguments.push(eval(running, frame, value).await?);
                }
                if !running.interp.is_callable(&function) {
                    let message = format!("{} is not a function", describe(tag));
                    return Err(running.interp.type_error(message));
                }
                running.interp.call(&function, this, &arguments)?
            }
            Expr::Import(specifier) => {
                let specifier = eval(running, frame, specifier).await?;
                running.interp.import_call(frame.scope, &specifier)?
            }
            // None of these can wait.
            _ => running.interp.eval(frame, expr)?,
        })
    })
}

async fn object(running: &mut Running, frame: &mut Frame, properties: &[Property]) -> Eval<Value> {
    let id = running.interp.plain();
    for property in properties {
        running.interp.charge(80);
        match property {
            Property::Pair { key, value } => {
                let proto = sets_proto(key, value);
                let key = property_key(running, frame, key).await?;
                let value = eval_named(running, frame, value, &key).await?;
                running.interp.define_pair(id, key, value, proto);
            }
            Property::Accessor { key, set, function } => {
                let key = property_key(running, frame, key).await?;
                running
                    .interp
                    .define_accessor(frame, id, key, *set, function);
            }
            Property::Spread(expr) => {
                let value = eval(running, frame, expr).await?;
                running.interp.copy_properties(&value, id)?;
            }
            // The parser leaves none outside patterns.
            Property::Default { .. } => {
                return Err(running.interp.type_error("this object cannot be made"));
            }
        }
    }
    Ok(Value::Object(id))
}

async fn assign(
    running: &mut Running,
    frame: &mut Frame,
    op: AssignOp,
    target: &Expr,
    value: &Expr,
) -> Eval<Value> {
    let reference = reference(running, frame, target).await?;
    let new = match op {
        AssignOp::Set => match &reference {
            Reference::Name(name) => {
                let name = running.interp.key(name);
                eval_named(running, frame, value, &name).await?
            }
            Reference::Member(..) | Reference::Private(..) => eval(running, frame, value).await?,
        },
        AssignOp::Apply(op) => {
            let old = running.interp.read(frame, &reference)?;
            let value = eval(running, frame, value).await?;
            running.interp.binary(op, old, value)?
        }
        AssignOp::Logical(op) => {
            let old = running.interp.read(frame, &reference)?;
            if settled(op, &old) {
                return Ok(old);
            }
            eval(running, frame, value).await?
        }
    };
    running.interp.write(frame, &reference, new.clone())?;
    Ok(new)
}

async fn invoke(
    running: &mut Running,
    frame: &mut Frame,
    callee: &Expr,
    arguments: &[Item],
    optional: bool,
) -> Eval<Value> {
    let (function, this) = self::callee(running, frame, callee).await?;
    if optional && function.is_nullish() {
        return Err(Abort::ShortCircuit);
    }
    let arguments = items(running, frame, arguments).await?;
    if !running.interp.is_callable(&function) {
        let message = format!("{} is not a function", describe(callee));
        return Err(running.interp.type_error(message));
    }
    running.interp.call(&function, this, &arguments)
}
