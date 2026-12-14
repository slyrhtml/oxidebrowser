//! Tokens into a syntax tree, by recursive descent.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use crate::{
    SyntaxError,
    ast::*,
    lexer::{Lexer, Piece, Spanned, Token},
};

/// Deepest that brackets, blocks and the like may sit inside one another. Each
/// level takes a few frames of the stack.
const MAX_NESTING: u32 = 200;
/// Tallest tree built. A long `a + b + c …` makes a tall tree without nesting,
/// and whatever walks or drops the tree does so by recursion.
const MAX_HEIGHT: u32 = 2000;
/// The stack the parser gives itself. A debug build takes about 3 MB to reach
/// [`MAX_NESTING`], which callers cannot be counted on to have spare.
const STACK: usize = 8 * 1024 * 1024;

/// Words that cannot name anything.
const RESERVED: &[&str] = &[
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "let",
    "new",
    "null",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

type Parsed<T> = Result<T, SyntaxError>;

/// What is allowed where the parser is.
#[derive(Debug, Clone, Copy, Default)]
struct Allowed {
    /// `return`
    in_function: bool,
    /// `continue` and `break`
    in_loop: bool,
    /// `break`
    in_switch: bool,
    /// Set in the head of a `for`, where `in` is not an operator.
    no_in: bool,
    /// `super.name`
    super_member: bool,
    /// `super()`
    super_call: bool,
    /// Set in an `async` function, where `await` is an operator.
    awaits: bool,
}

/// What has been seen of the function, or script, being read.
#[derive(Debug, Default)]
struct Facts {
    vars: Vec<Name>,
    /// The same names, to keep the list short of repeats.
    declared: HashSet<Name>,
    strict: bool,
    arguments: bool,
}

enum Infix {
    Binary(BinaryOp),
    Logical(LogicalOp),
}

/// What a private name of a class was declared as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Declared {
    Get,
    Set,
    /// A field, a method, or a getter with its setter.
    Whole,
}

/// The private names of a class being read.
#[derive(Debug, Default)]
struct Privates {
    /// With whether each is static.
    declared: HashMap<Name, (Declared, bool)>,
    /// What was used and where, to be checked once all are declared.
    used: Vec<(Name, usize)>,
}

/// What a module says it takes and gives, as it is gathered.
#[derive(Debug, Default)]
struct Links {
    requests: Vec<Name>,
    imports: Vec<Import>,
    exports: Vec<Export>,
}

impl Links {
    /// The place of an address among those asked for.
    fn request(&mut self, address: Name) -> usize {
        match self.requests.iter().position(|known| *known == address) {
            Some(at) => at,
            None => {
                self.requests.push(address);
                self.requests.len() - 1
            }
        }
    }
}

/// What the value of `export default` is bound to. No script can write it.
pub(crate) const DEFAULT: &str = "%default";

/// What a `(` at the start of an expression turned out to open.
enum Opened {
    Arrow(Expr),
    Value(Expr),
}

/// Reads a whole script.
pub fn parse(source: &str) -> Result<Program, SyntaxError> {
    on_parser_thread(|| program(source))
}

/// Reads a whole module.
pub fn parse_module(source: &str) -> Result<Module, SyntaxError> {
    on_parser_thread(|| module(source))
}

fn on_parser_thread<T: Send>(
    read: impl FnOnce() -> Result<T, SyntaxError> + Send,
) -> Result<T, SyntaxError> {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            .name("script parser".to_owned())
            .stack_size(STACK);
        match thread.spawn_scoped(scope, read) {
            Ok(parsing) => parsing
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Err(error) => Err(SyntaxError {
                message: format!("the parser could not start: {error}"),
                line: 1,
                column: 1,
                unsupported: false,
            }),
        }
    })
}

fn start(source: &str) -> Result<Parser<'_>, SyntaxError> {
    let mut lexer = Lexer::new(source);
    let current = lexer.next()?;
    Ok(Parser {
        lexer,
        current,
        allowed: Allowed::default(),
        labels: Vec::new(),
        just_labelled: 0,
        nesting: 0,
        height: 0,
        facts: Facts::default(),
        covers: Vec::new(),
        method: None,
        awaited: 0,
        links: None,
        privates: Vec::new(),
    })
}

fn program(source: &str) -> Result<Program, SyntaxError> {
    let mut parser = start(source)?;
    let mut body = Vec::new();
    let mut prologue = true;
    while parser.current.token != Token::End {
        body.push(parser.statement()?);
        parser.directive(&body, &mut prologue);
    }
    parser.finish(body)
}

fn module(source: &str) -> Result<Module, SyntaxError> {
    let mut parser = start(source)?;
    parser.links = Some(Links::default());
    // Everything in a module is strict.
    parser.facts.strict = true;
    let mut body = Vec::new();
    while parser.current.token != Token::End {
        match parser.word() {
            Some("import") if !parser.import_is_an_expression()? => parser.import()?,
            Some("export") => body.extend(parser.export()?),
            _ => body.push(parser.statement()?),
        }
    }
    let links = parser.links.take().unwrap_or_default();
    let body = parser.finish(body)?;
    check_links(source, &body, &links)?;
    Ok(Module {
        body,
        requests: links.requests,
        imports: links.imports,
        exports: links.exports,
    })
}

/// What can only be told once the whole module has been read: that no name is
/// declared or exported twice, and that what is exported is there.
fn check_links(source: &str, body: &Program, links: &Links) -> Result<(), SyntaxError> {
    let fail = |line: u32, message: String| {
        Err(SyntaxError {
            message,
            line,
            column: 1,
            unsupported: false,
        })
    };
    let end = u32::try_from(source.lines().count()).unwrap_or(u32::MAX);
    let mut declared: HashSet<Name> = HashSet::new();
    let twice = |name: &Name, line| fail(line, format!("`{name}` has already been declared"));
    for import in &links.imports {
        if !declared.insert(import.local.clone()) {
            return twice(&import.local, import.line);
        }
    }
    for statement in &body.body {
        let mut names = Vec::new();
        match &statement.kind {
            StmtKind::Declare(DeclKind::Let | DeclKind::Const, list) => {
                for declarator in list {
                    declarator
                        .pattern
                        .names(&mut |name| names.push(name.clone()));
                }
            }
            StmtKind::Function(function) => names.extend(function.name.clone()),
            StmtKind::Class(class) => names.extend(class.name.clone()),
            StmtKind::ExportDefault(_) => names.push(DEFAULT.into()),
            _ => {}
        }
        for name in names {
            if body.vars.contains(&name) || !declared.insert(name.clone()) {
                return twice(&name, statement.line);
            }
        }
    }
    if let Some(name) = body.vars.iter().find(|name| declared.contains(*name)) {
        return twice(name, end);
    }
    let mut exported = HashSet::new();
    for export in &links.exports {
        let name = match export {
            Export::Local { name, local } => {
                if !declared.contains(local) && !body.vars.contains(local) {
                    return fail(end, format!("there is no `{local}` to export"));
                }
                name
            }
            Export::Indirect { name, .. } | Export::Namespace { name, .. } => name,
            Export::Star { .. } => continue,
        };
        if !exported.insert(name) {
            return fail(end, format!("`{name}` is exported twice"));
        }
    }
    Ok(())
}

struct Parser<'a> {
    lexer: Lexer<'a>,
    current: Spanned,
    allowed: Allowed,
    /// The labels around what is being read, and whether each names a loop.
    labels: Vec<(Name, bool)>,
    /// How many of the last of those are on the statement about to be read.
    just_labelled: usize,
    nesting: u32,
    /// How tall the tree just built is.
    height: u32,
    facts: Facts,
    /// Where the `{ a = 1 }`s are that have not yet turned out to be part of a
    /// pattern.
    covers: Vec<usize>,
    /// Set just before reading a method of a class: whether it may call
    /// `super()`.
    method: Option<bool>,
    /// How many `await`s have been read, to tell whether one was in a part
    /// that cannot hold them.
    awaited: u32,
    /// In a module: what it takes and gives.
    links: Option<Links>,
    /// Of each class around what is being read.
    privates: Vec<Privates>,
}

fn text(name: &str) -> Text {
    name.encode_utf16().collect::<Vec<_>>().into()
}

fn is_target(expr: &Expr) -> bool {
    matches!(expr, Expr::Name(_) | Expr::Member { .. })
}

fn deletes_private(value: &Expr) -> bool {
    match value {
        Expr::Member {
            key: MemberKey::Private(_),
            ..
        } => true,
        Expr::OptionalChain(inner) => deletes_private(inner),
        _ => false,
    }
}

/// The constructor of a class that writes none: one that extends another hands
/// it everything.
fn default_constructor(derived: bool) -> Arc<Function> {
    // Not a name a script can write.
    let rest: Name = "%arguments".into();
    let body = if derived {
        let arguments = vec![Item {
            value: Expr::Name(rest.clone()),
            spread: true,
        }];
        vec![Stmt {
            kind: StmtKind::Expr(Expr::SuperCall(arguments)),
            line: 1,
        }]
    } else {
        Vec::new()
    };
    Arc::new(Function {
        name: None,
        parameters: Vec::new(),
        rest: derived.then_some(Pattern::Name(rest)),
        body,
        arrow: false,
        vars: Vec::new(),
        strict: true,
        uses_arguments: false,
        method: true,
        is_async: false,
    })
}

/// Whether a pattern gives values to names and nothing else.
fn names_only(pattern: &Pattern) -> bool {
    match pattern {
        Pattern::Name(_) => true,
        Pattern::Member(_) => false,
        Pattern::Array { elements, rest } => {
            elements.iter().flatten().all(|e| names_only(&e.pattern))
                && rest.as_deref().is_none_or(names_only)
        }
        Pattern::Object { properties, rest } => {
            properties.iter().all(|(_, e)| names_only(&e.pattern))
                && rest.as_deref().is_none_or(names_only)
        }
    }
}

fn assign_op(token: &Token) -> Option<AssignOp> {
    use BinaryOp::*;
    let Token::Punct(punct) = token else {
        return None;
    };
    Some(match *punct {
        "=" => AssignOp::Set,
        "+=" => AssignOp::Apply(Add),
        "-=" => AssignOp::Apply(Subtract),
        "*=" => AssignOp::Apply(Multiply),
        "/=" => AssignOp::Apply(Divide),
        "%=" => AssignOp::Apply(Remainder),
        "**=" => AssignOp::Apply(Power),
        "<<=" => AssignOp::Apply(ShiftLeft),
        ">>=" => AssignOp::Apply(ShiftRight),
        ">>>=" => AssignOp::Apply(ShiftRightUnsigned),
        "&=" => AssignOp::Apply(BitAnd),
        "|=" => AssignOp::Apply(BitOr),
        "^=" => AssignOp::Apply(BitXor),
        "&&=" => AssignOp::Logical(LogicalOp::And),
        "||=" => AssignOp::Logical(LogicalOp::Or),
        "??=" => AssignOp::Logical(LogicalOp::Coalesce),
        _ => return None,
    })
}

/// A binary operator and how tightly it binds.
fn infix(token: &Token) -> Option<(Infix, u8)> {
    use BinaryOp::*;
    use Infix::{Binary, Logical};
    let written = match token {
        Token::Punct(punct) => punct,
        Token::Name(word) => &**word,
        _ => return None,
    };
    Some(match written {
        "??" => (Logical(LogicalOp::Coalesce), 1),
        "||" => (Logical(LogicalOp::Or), 1),
        "&&" => (Logical(LogicalOp::And), 2),
        "|" => (Binary(BitOr), 3),
        "^" => (Binary(BitXor), 4),
        "&" => (Binary(BitAnd), 5),
        "==" => (Binary(Equal), 6),
        "!=" => (Binary(NotEqual), 6),
        "===" => (Binary(StrictEqual), 6),
        "!==" => (Binary(StrictNotEqual), 6),
        "<" => (Binary(Less), 7),
        "<=" => (Binary(LessOrEqual), 7),
        ">" => (Binary(Greater), 7),
        ">=" => (Binary(GreaterOrEqual), 7),
        "in" => (Binary(In), 7),
        "instanceof" => (Binary(InstanceOf), 7),
        "<<" => (Binary(ShiftLeft), 8),
        ">>" => (Binary(ShiftRight), 8),
        ">>>" => (Binary(ShiftRightUnsigned), 8),
        "+" => (Binary(Add), 9),
        "-" => (Binary(Subtract), 9),
        "*" => (Binary(Multiply), 10),
        "/" => (Binary(Divide), 10),
        "%" => (Binary(Remainder), 10),
        "**" => (Binary(Power), 11),
        _ => return None,
    })
}

impl Parser<'_> {
    /// The script or module whose statements have all been read.
    fn finish(self, body: Vec<Stmt>) -> Parsed<Program> {
        if let Some(&at) = self.covers.first() {
            let message = "`=` in an object is only for destructuring";
            return Err(self.lexer.error(at, message, false));
        }
        Ok(Program {
            body,
            vars: self.facts.vars,
            strict: self.facts.strict,
        })
    }

    /// Whether this `import` is `import(…)` or `import.meta`.
    fn import_is_an_expression(&self) -> Parsed<bool> {
        let next = self.lexer.clone().next()?;
        Ok(matches!(next.token, Token::Punct("(" | ".")))
    }

    fn expect_word(&mut self, word: &str) -> Parsed<()> {
        if self.eat_word(word)? {
            Ok(())
        } else {
            self.fail(format!("expected `{word}`"))
        }
    }

    /// A name another module knows something by, which may be any word or a
    /// string.
    fn module_name(&mut self) -> Parsed<Name> {
        let name = match &self.current.token {
            Token::Name(word) => word.clone(),
            Token::String(units) => match String::from_utf16(units) {
                Ok(name) => name.into(),
                Err(_) => return self.fail("a name of half a character"),
            },
            _ => return self.unexpected(),
        };
        self.advance()?;
        Ok(name)
    }

    /// The address after `from`, and the `;` that ends the statement.
    fn module_address(&mut self) -> Parsed<usize> {
        let Token::String(_) = self.current.token else {
            return self.fail("expected the address of a module, in quotes");
        };
        let address = self.module_name()?;
        if self.word() == Some("with") && !self.current.newline_before {
            return self.unsupported("import attributes are");
        }
        self.semicolon()?;
        let links = self.links.get_or_insert_default();
        Ok(links.request(address))
    }

    /// An `import` declaration.
    fn import(&mut self) -> Parsed<()> {
        let line = self.current.line;
        self.advance()?;
        // `import "address";` takes nothing.
        if matches!(self.current.token, Token::String(_)) {
            return self.module_address().map(drop);
        }
        let mut taken: Vec<(Option<Name>, Name)> = Vec::new();
        let mut more = true;
        if self.identifier().is_some() {
            taken.push((Some("default".into()), self.binding()?));
            more = self.eat(",")?;
        }
        if more {
            if self.eat("*")? {
                self.expect_word("as")?;
                taken.push((None, self.binding()?));
            } else {
                self.expect("{")?;
                while !self.eat("}")? {
                    let written = self.identifier();
                    let name = self.module_name()?;
                    let local = if self.eat_word("as")? {
                        self.binding()?
                    } else if let Some(local) = written {
                        local
                    } else {
                        return self.fail("expected `as`");
                    };
                    taken.push((Some(name), local));
                    if !self.eat(",")? {
                        self.expect("}")?;
                        break;
                    }
                }
            }
        }
        self.expect_word("from")?;
        let from = self.module_address()?;
        let links = self.links.get_or_insert_default();
        links
            .imports
            .extend(taken.into_iter().map(|(name, local)| Import {
                from,
                name,
                local,
                line,
            }));
        Ok(())
    }

    /// An `export` declaration, and the statement in it if there is one.
    fn export(&mut self) -> Parsed<Option<Stmt>> {
        let line = self.current.line;
        self.advance()?;
        if self.eat("*")? {
            let name = if self.eat_word("as")? {
                Some(self.module_name()?)
            } else {
                None
            };
            self.expect_word("from")?;
            let from = self.module_address()?;
            let export = match name {
                Some(name) => Export::Namespace { name, from },
                None => Export::Star { from },
            };
            self.links.get_or_insert_default().exports.push(export);
            return Ok(None);
        }
        if self.eat("{")? {
            self.export_list(line)?;
            return Ok(None);
        }
        if self.eat_word("default")? {
            return Ok(Some(self.export_default(line)?));
        }
        let declares = matches!(
            self.word(),
            Some("var" | "let" | "const" | "function" | "class")
        ) || self.word() == Some("async") && self.before_function()?;
        if !declares {
            return self.unexpected();
        }
        let statement = self.statement()?;
        let mut names = Vec::new();
        match &statement.kind {
            StmtKind::Declare(_, list) => {
                for declarator in list {
                    declarator
                        .pattern
                        .names(&mut |name| names.push(name.clone()));
                }
            }
            StmtKind::Function(function) => names.extend(function.name.clone()),
            StmtKind::Class(class) => names.extend(class.name.clone()),
            _ => {}
        }
        let links = self.links.get_or_insert_default();
        links
            .exports
            .extend(names.into_iter().map(|name| Export::Local {
                local: name.clone(),
                name,
            }));
        Ok(Some(statement))
    }

    /// `export { a, b as c }`, from after the `{`, perhaps `from` elsewhere.
    fn export_list(&mut self, line: u32) -> Parsed<()> {
        // What is here, under what name, and whether it could name a variable.
        let mut listed = Vec::new();
        while !self.eat("}")? {
            let usable = self.identifier().is_some();
            let local = self.module_name()?;
            let name = if self.eat_word("as")? {
                self.module_name()?
            } else {
                local.clone()
            };
            listed.push((local, name, usable));
            if !self.eat(",")? {
                self.expect("}")?;
                break;
            }
        }
        let from = if self.eat_word("from")? {
            Some(self.module_address()?)
        } else {
            self.semicolon()?;
            None
        };
        for (local, name, usable) in listed {
            let export = match from {
                Some(from) => Export::Indirect {
                    name,
                    from,
                    import: local,
                    line,
                },
                None if usable => Export::Local { name, local },
                None => return self.fail(format!("`{local}` cannot be exported from here")),
            };
            self.links.get_or_insert_default().exports.push(export);
        }
        Ok(())
    }

    /// What follows `export default`.
    fn export_default(&mut self, line: u32) -> Parsed<Stmt> {
        let is_async = self.word() == Some("async") && self.before_function()?;
        let (kind, local): (StmtKind, Name) = if is_async || self.word() == Some("function") {
            // Declared like any other function, with a name of its own or not.
            if is_async {
                self.advance()?;
            }
            self.advance()?;
            if self.is("*") {
                return self.unsupported("generators are");
            }
            let name = match self.identifier() {
                Some(name) => {
                    self.advance()?;
                    name
                }
                None => DEFAULT.into(),
            };
            let function = self.function(Some(name.clone()), is_async)?;
            (StmtKind::Function(function), name)
        } else if self.eat_word("class")? {
            let name = self.identifier().filter(|name| &**name != "extends");
            match name {
                Some(name) => {
                    self.advance()?;
                    let class = self.class(Some(name.clone()))?;
                    (StmtKind::Class(class), name)
                }
                None => {
                    let class = Expr::Class(self.class(None)?);
                    (StmtKind::ExportDefault(class), DEFAULT.into())
                }
            }
        } else {
            let value = self.assignment()?;
            self.semicolon()?;
            (StmtKind::ExportDefault(value), DEFAULT.into())
        };
        let links = self.links.get_or_insert_default();
        links.exports.push(Export::Local {
            name: "default".into(),
            local,
        });
        Ok(Stmt { kind, line })
    }

    fn advance(&mut self) -> Parsed<()> {
        if matches!(&self.current.token, Token::Name(word) if &**word == "arguments") {
            self.facts.arguments = true;
        }
        self.current = self.lexer.next()?;
        Ok(())
    }

    /// Turns strictness on for `"use strict"` among the strings that a script
    /// or function starts with. `prologue` is cleared at the first statement
    /// that is something else.
    fn directive(&mut self, body: &[Stmt], prologue: &mut bool) {
        let Some(Stmt {
            kind: StmtKind::Expr(Expr::String(value)),
            ..
        }) = body.last()
        else {
            *prologue = false;
            return;
        };
        if *prologue && **value == *text("use strict") {
            self.facts.strict = true;
        }
    }

    fn fail<T>(&self, message: impl Into<String>) -> Parsed<T> {
        Err(self.lexer.error(self.current.at, message, false))
    }

    /// For what the language has and this engine does not yet.
    fn unsupported<T>(&self, what: &str) -> Parsed<T> {
        let message = format!("{what} not supported yet");
        Err(self.lexer.error(self.current.at, message, true))
    }

    fn unexpected<T>(&self) -> Parsed<T> {
        match &self.current.token {
            Token::End => self.fail("the script ends too soon"),
            Token::Punct(punct) => self.fail(format!("unexpected `{punct}`")),
            Token::Name(word) => self.fail(format!("unexpected `{word}`")),
            Token::Number(_) => self.fail("unexpected number"),
            Token::String(_) => self.fail("unexpected string"),
            Token::Template(_) => self.fail("unexpected template"),
        }
    }

    fn is(&self, punct: &str) -> bool {
        matches!(self.current.token, Token::Punct(found) if found == punct)
    }

    fn eat(&mut self, punct: &str) -> Parsed<bool> {
        let found = self.is(punct);
        if found {
            self.advance()?;
        }
        Ok(found)
    }

    fn expect(&mut self, punct: &str) -> Parsed<()> {
        if self.eat(punct)? {
            Ok(())
        } else {
            self.fail(format!("expected `{punct}`"))
        }
    }

    fn word(&self) -> Option<&str> {
        match &self.current.token {
            Token::Name(word) => Some(word),
            _ => None,
        }
    }

    fn eat_word(&mut self, word: &str) -> Parsed<bool> {
        let found = self.word() == Some(word);
        if found {
            self.advance()?;
        }
        Ok(found)
    }

    /// The current word, if it can name a variable.
    fn identifier(&self) -> Option<Name> {
        match &self.current.token {
            Token::Name(word) if self.allowed.awaits && &**word == "await" => None,
            Token::Name(word) if !RESERVED.contains(&&**word) => Some(word.clone()),
            _ => None,
        }
    }

    /// Reads the name, or the pattern of names, that something is declared by.
    fn pattern(&mut self) -> Parsed<Pattern> {
        if self.is("{") || self.is("[") {
            let before = self.awaited;
            let written = self.primary()?;
            self.no_await_since(before, "`await` in a pattern is")?;
            return self.pattern_of(written, true);
        }
        Ok(Pattern::Name(self.binding()?))
    }

    /// Reads what was parsed as an expression as a pattern. A `declaration`
    /// gives values to names only.
    fn pattern_of(&mut self, written: Expr, declaration: bool) -> Parsed<Pattern> {
        Ok(match written {
            Expr::Name(name) => Pattern::Name(name),
            Expr::Member { .. } if !declaration => Pattern::Member(Box::new(written)),
            Expr::Array(items) => {
                let count = items.len();
                let mut elements = Vec::with_capacity(count);
                let mut rest = None;
                for (at, item) in items.into_iter().enumerate() {
                    match item {
                        None => elements.push(None),
                        Some(Item {
                            value,
                            spread: true,
                        }) => {
                            if at + 1 != count {
                                return self.fail("nothing can come after `...`");
                            }
                            rest = Some(Box::new(self.pattern_of(value, declaration)?));
                        }
                        Some(Item { value, .. }) => {
                            elements.push(Some(self.element_of(value, declaration)?));
                        }
                    }
                }
                Pattern::Array { elements, rest }
            }
            Expr::Object(written) => {
                let count = written.len();
                let mut properties = Vec::with_capacity(count);
                let mut rest = None;
                for (at, property) in written.into_iter().enumerate() {
                    match property {
                        Property::Pair { key, value } => {
                            properties.push((key, self.element_of(value, declaration)?));
                        }
                        Property::Default { name, value } => {
                            // Now accounted for.
                            self.covers.pop();
                            let key = Key::Fixed(text(&name));
                            let element = Element {
                                pattern: Pattern::Name(name),
                                default: Some(value),
                            };
                            properties.push((key, element));
                        }
                        Property::Spread(value) if at + 1 == count => {
                            rest = Some(Box::new(self.pattern_of(value, declaration)?));
                        }
                        _ => return self.fail("this cannot be destructured into"),
                    }
                }
                Pattern::Object { properties, rest }
            }
            _ => return self.fail("this cannot be assigned to"),
        })
    }

    /// A part of a pattern, which may say what to use if there is nothing.
    fn element_of(&mut self, written: Expr, declaration: bool) -> Parsed<Element> {
        let (pattern, default) = match written {
            Expr::Assign {
                op: AssignOp::Set,
                target,
                value,
            } => (self.pattern_of(*target, declaration)?, Some(*value)),
            // Already read as a pattern, on seeing its `=`.
            Expr::Destructure { pattern, value } => {
                if declaration && !names_only(&pattern) {
                    return self.fail("only names can be declared");
                }
                (*pattern, Some(*value))
            }
            other => (self.pattern_of(other, declaration)?, None),
        };
        Ok(Element { pattern, default })
    }

    /// Reads the name something is declared by.
    fn binding(&mut self) -> Parsed<Name> {
        let Some(name) = self.identifier() else {
            return self.unexpected();
        };
        self.advance()?;
        Ok(name)
    }

    /// Ends a statement: with a `;`, or without one where the language lets it
    /// be left out.
    fn semicolon(&mut self) -> Parsed<()> {
        if self.eat(";")?
            || self.is("}")
            || self.current.token == Token::End
            || self.current.newline_before
        {
            Ok(())
        } else {
            self.fail("expected `;`")
        }
    }

    /// Parses something one level further in.
    fn nested<T>(&mut self, parse: impl FnOnce(&mut Self) -> Parsed<T>) -> Parsed<T> {
        self.nesting += 1;
        if self.nesting > MAX_NESTING {
            return self.fail("nested too deeply");
        }
        let outside = std::mem::replace(&mut self.height, 0);
        let parsed = parse(self)?;
        self.nesting -= 1;
        self.taller()?;
        self.height = self.height.max(outside);
        Ok(parsed)
    }

    fn taller(&mut self) -> Parsed<()> {
        self.height += 1;
        if self.height > MAX_HEIGHT {
            return self.fail("too long a chain");
        }
        Ok(())
    }

    /// Parses inside brackets, where `in` is an operator again.
    fn bracketed<T>(&mut self, parse: impl FnOnce(&mut Self) -> Parsed<T>) -> Parsed<T> {
        let no_in = std::mem::replace(&mut self.allowed.no_in, false);
        let parsed = parse(self)?;
        self.allowed.no_in = no_in;
        Ok(parsed)
    }

    fn no_await_since(&self, before: u32, what: &str) -> Parsed<()> {
        if self.awaited == before {
            Ok(())
        } else {
            self.unsupported(what)
        }
    }

    /// Whether `function` is next, on the same line.
    fn before_function(&self) -> Parsed<bool> {
        let next = self.lexer.clone().next()?;
        Ok(!next.newline_before && matches!(&next.token, Token::Name(w) if &**w == "function"))
    }

    fn statement(&mut self) -> Parsed<Stmt> {
        self.nested(|parser| {
            let line = parser.current.line;
            let kind = parser.statement_kind()?;
            Ok(Stmt { kind, line })
        })
    }

    fn statement_kind(&mut self) -> Parsed<StmtKind> {
        // A loop is what its labels may be continued by.
        let labels = std::mem::take(&mut self.just_labelled);
        if matches!(self.word(), Some("for" | "while" | "do")) {
            let from = self.labels.len().saturating_sub(labels);
            for (_, names_a_loop) in &mut self.labels[from..] {
                *names_a_loop = true;
            }
        }
        if self.is("{") {
            return Ok(StmtKind::Block(self.block()?));
        }
        if self.eat(";")? {
            return Ok(StmtKind::Empty);
        }
        match self.word() {
            Some("var" | "let" | "const") => {
                let (kind, declarators) = self.declaration()?;
                self.semicolon()?;
                Ok(StmtKind::Declare(kind, declarators))
            }
            Some("function") => self.function_statement(false),
            Some("async") if self.before_function()? => {
                self.advance()?;
                self.function_statement(true)
            }
            Some("if") => {
                self.advance()?;
                let test = self.condition()?;
                let then = Box::new(self.statement()?);
                let other = if self.eat_word("else")? {
                    Some(Box::new(self.statement()?))
                } else {
                    None
                };
                Ok(StmtKind::If { test, then, other })
            }
            Some("for") => self.for_statement(),
            Some("while") => {
                self.advance()?;
                let test = self.condition()?;
                let body = self.loop_body()?;
                Ok(StmtKind::While { test, body })
            }
            Some("do") => {
                self.advance()?;
                let body = self.loop_body()?;
                if !self.eat_word("while")? {
                    return self.fail("expected `while`");
                }
                let test = self.condition()?;
                // This `;` may be left out even mid-line.
                self.eat(";")?;
                Ok(StmtKind::DoWhile { body, test })
            }
            Some("break") => Ok(StmtKind::Break(self.jump(false)?)),
            Some("continue") => Ok(StmtKind::Continue(self.jump(true)?)),
            Some("return") => {
                if !self.allowed.in_function {
                    return self.fail("`return` outside a function");
                }
                self.advance()?;
                let bare = self.is(";")
                    || self.is("}")
                    || self.current.token == Token::End
                    || self.current.newline_before;
                let value = if bare { None } else { Some(self.expression()?) };
                self.semicolon()?;
                Ok(StmtKind::Return(value))
            }
            Some("throw") => {
                self.advance()?;
                if self.current.newline_before {
                    return self.fail("nothing to throw on the line of `throw`");
                }
                let value = self.expression()?;
                self.semicolon()?;
                Ok(StmtKind::Throw(value))
            }
            Some("try") => self.try_statement(),
            Some("switch") => self.switch_statement(),
            Some("debugger") => {
                self.advance()?;
                self.semicolon()?;
                Ok(StmtKind::Empty)
            }
            Some("class") => {
                self.advance()?;
                let name = self.binding()?;
                Ok(StmtKind::Class(self.class(Some(name))?))
            }
            Some("export") => self.fail("`export` is only for the top level of a module"),
            Some("import") if !self.import_is_an_expression()? => {
                self.fail("`import` is only for the top level of a module")
            }
            Some("with") => self.unsupported("`with` is"),
            _ => {
                let value = self.expression()?;
                if let Expr::Name(label) = &value
                    && self.eat(":")?
                {
                    return self.labelled(label.clone(), labels);
                }
                self.semicolon()?;
                Ok(StmtKind::Expr(value))
            }
        }
    }

    /// From `function`, where it declares something.
    fn function_statement(&mut self, is_async: bool) -> Parsed<StmtKind> {
        self.advance()?;
        if self.is("*") {
            return self.unsupported("generators are");
        }
        let name = self.binding()?;
        let function = self.function(Some(name), is_async)?;
        Ok(StmtKind::Function(function))
    }

    /// What follows `label:`. `before` counts the labels already on it.
    fn labelled(&mut self, label: Name, before: usize) -> Parsed<StmtKind> {
        if self.labels.iter().any(|(known, _)| *known == label) {
            return self.fail(format!("the label `{label}` is already in use"));
        }
        self.labels.push((label.clone(), false));
        self.just_labelled = before + 1;
        let body = Box::new(self.statement()?);
        self.labels.pop();
        Ok(StmtKind::Labelled { label, body })
    }

    /// `break` or `continue`, with the label it names.
    fn jump(&mut self, continuing: bool) -> Parsed<Option<Name>> {
        let unlabelled = self.allowed.in_loop || !continuing && self.allowed.in_switch;
        self.advance()?;
        let label = self.identifier().filter(|_| !self.current.newline_before);
        match &label {
            Some(label) => {
                let found = self.labels.iter().find(|(known, _)| known == label);
                if !found.is_some_and(|&(_, names_a_loop)| names_a_loop || !continuing) {
                    return self.fail(format!("no label `{label}` to go to from here"));
                }
                self.advance()?;
            }
            None if !unlabelled => return self.fail("nothing here to leave or continue"),
            None => {}
        }
        self.semicolon()?;
        Ok(label)
    }

    fn block(&mut self) -> Parsed<Vec<Stmt>> {
        self.expect("{")?;
        let mut body = Vec::new();
        while !self.eat("}")? {
            if self.current.token == Token::End {
                return self.unexpected();
            }
            body.push(self.statement()?);
        }
        Ok(body)
    }

    /// The bracketed test of `if`, `while` and `switch`.
    fn condition(&mut self) -> Parsed<Expr> {
        self.expect("(")?;
        let test = self.expression()?;
        self.expect(")")?;
        Ok(test)
    }

    fn loop_body(&mut self) -> Parsed<Box<Stmt>> {
        let outside = std::mem::replace(&mut self.allowed.in_loop, true);
        let body = self.statement()?;
        self.allowed.in_loop = outside;
        Ok(Box::new(body))
    }

    /// `var`, `let` or `const` and what follows, up to the `;`.
    fn declaration(&mut self) -> Parsed<(DeclKind, Vec<Declarator>)> {
        let kind = match self.word() {
            Some("var") => DeclKind::Var,
            Some("let") => DeclKind::Let,
            _ => DeclKind::Const,
        };
        self.advance()?;
        let mut declarators = Vec::new();
        loop {
            let pattern = self.pattern()?;
            if kind == DeclKind::Var {
                let facts = &mut self.facts;
                pattern.names(&mut |name| {
                    if facts.declared.insert(name.clone()) {
                        facts.vars.push(name.clone());
                    }
                });
            }
            let value = if self.eat("=")? {
                Some(self.assignment()?)
            } else {
                None
            };
            let each = self.allowed.no_in && matches!(self.word(), Some("in" | "of"));
            if value.is_none() && !each {
                if kind == DeclKind::Const {
                    return self.fail("a `const` needs a value");
                }
                if !matches!(pattern, Pattern::Name(_)) {
                    return self.fail("destructuring needs a value");
                }
            }
            declarators.push(Declarator { pattern, value });
            if !self.eat(",")? {
                return Ok((kind, declarators));
            }
        }
    }

    fn for_statement(&mut self) -> Parsed<StmtKind> {
        self.advance()?;
        if self.word() == Some("await") {
            return self.unsupported("`for await` is");
        }
        self.expect("(")?;
        if self.eat(";")? {
            return self.for_rest(None);
        }
        let line = self.current.line;
        let before = self.awaited;
        self.allowed.no_in = true;
        // With the one thing a `for … of` would give its values to.
        let (init, declared, only) = if matches!(self.word(), Some("var" | "let" | "const")) {
            let (kind, declarators) = self.declaration()?;
            let only = match &declarators[..] {
                [one] if one.value.is_none() => Some(Ok(one.pattern.clone())),
                _ => None,
            };
            (StmtKind::Declare(kind, declarators), Some(kind), only)
        } else {
            let value = self.expression()?;
            (StmtKind::Expr(value.clone()), None, Some(Err(value)))
        };
        self.allowed.no_in = false;

        let of = self.word() == Some("of");
        if of || self.word() == Some("in") {
            let target = match only {
                Some(Ok(pattern)) => pattern,
                Some(Err(written)) => self.pattern_of(written, false)?,
                None => return self.fail("this loop needs one thing to assign to"),
            };
            self.no_await_since(before, "`await` in what a loop assigns to is")?;
            self.advance()?;
            let object = if of {
                self.assignment()?
            } else {
                self.expression()?
            };
            self.expect(")")?;
            let body = self.loop_body()?;
            return Ok(StmtKind::ForEach {
                of,
                declared,
                target,
                object,
                body,
            });
        }
        self.expect(";")?;
        self.for_rest(Some(Box::new(Stmt { kind: init, line })))
    }

    fn for_rest(&mut self, init: Option<Box<Stmt>>) -> Parsed<StmtKind> {
        let test = if self.is(";") {
            None
        } else {
            Some(self.expression()?)
        };
        self.expect(";")?;
        let update = if self.is(")") {
            None
        } else {
            Some(self.expression()?)
        };
        self.expect(")")?;
        let body = self.loop_body()?;
        Ok(StmtKind::For {
            init,
            test,
            update,
            body,
        })
    }

    fn try_statement(&mut self) -> Parsed<StmtKind> {
        self.advance()?;
        let block = self.block()?;
        let handler = if self.eat_word("catch")? {
            let parameter = if self.eat("(")? {
                let parameter = self.pattern()?;
                self.expect(")")?;
                Some(parameter)
            } else {
                None
            };
            let body = self.block()?;
            Some(Catch { parameter, body })
        } else {
            None
        };
        let finalizer = if self.eat_word("finally")? {
            Some(self.block()?)
        } else {
            None
        };
        if handler.is_none() && finalizer.is_none() {
            return self.fail("expected `catch` or `finally`");
        }
        Ok(StmtKind::Try {
            block,
            handler,
            finalizer,
        })
    }

    fn switch_statement(&mut self) -> Parsed<StmtKind> {
        self.advance()?;
        let value = self.condition()?;
        self.expect("{")?;
        let outside = std::mem::replace(&mut self.allowed.in_switch, true);
        let mut cases: Vec<Case> = Vec::new();
        while !self.eat("}")? {
            let test = if self.eat_word("case")? {
                Some(self.expression()?)
            } else if self.word() == Some("default") {
                if cases.iter().any(|c| c.test.is_none()) {
                    return self.fail("a second `default`");
                }
                self.advance()?;
                None
            } else {
                return self.fail("expected `case` or `default`");
            };
            self.expect(":")?;
            let mut body = Vec::new();
            while !(self.is("}") || matches!(self.word(), Some("case" | "default"))) {
                if self.current.token == Token::End {
                    return self.unexpected();
                }
                body.push(self.statement()?);
            }
            cases.push(Case { test, body });
        }
        self.allowed.in_switch = outside;
        Ok(StmtKind::Switch { value, cases })
    }

    /// Parameters and body, after `function` and the name.
    fn function(&mut self, name: Option<Name>, is_async: bool) -> Parsed<Arc<Function>> {
        let method = self.method.take();
        // What a function waits for is its own affair.
        let awaited = self.awaited;
        let outside = self.enter_function();
        // Parameters cannot wait, whatever is around the function.
        let around = std::mem::replace(&mut self.allowed.awaits, false);
        self.expect("(")?;
        let mut parameters = Vec::new();
        let mut rest = None;
        while !self.is(")") {
            if self.eat("...")? {
                rest = Some(self.pattern()?);
                break;
            }
            let pattern = self.pattern()?;
            let default = if self.eat("=")? {
                Some(self.bracketed(Self::assignment)?)
            } else {
                None
            };
            parameters.push(Element { pattern, default });
            if !self.eat(",")? {
                break;
            }
        }
        self.expect(")")?;
        self.allowed.awaits = around;
        let supers = (method.is_some(), method == Some(true));
        let body = self.function_body(supers, is_async)?;
        let inside = self.leave_function(outside);
        self.awaited = awaited;
        Ok(Arc::new(Function {
            name,
            parameters,
            rest,
            body,
            arrow: false,
            vars: inside.vars,
            strict: inside.strict,
            uses_arguments: inside.arguments,
            method: method.is_some(),
            is_async,
        }))
    }

    /// What follows `class` and the name.
    fn class(&mut self, name: Option<Name>) -> Parsed<Arc<Class>> {
        // Everything in a class is strict.
        let strict = std::mem::replace(&mut self.facts.strict, true);
        let before = self.awaited;
        let parent = if self.eat_word("extends")? {
            Some(self.nested(|parser| parser.postfix(None))?)
        } else {
            None
        };
        self.expect("{")?;
        // What it extends does not see its private names; its body does.
        self.privates.push(Privates::default());
        let mut constructor = None;
        let mut members = Vec::new();
        while !self.eat("}")? {
            if self.eat(";")? {
                continue;
            }
            self.class_member(parent.is_some(), &mut constructor, &mut members)?;
        }
        self.leave_privates()?;
        self.no_await_since(before, "`await` in the head or keys of a class is")?;
        self.facts.strict = strict;
        let constructor = constructor.unwrap_or_else(|| default_constructor(parent.is_some()));
        Ok(Arc::new(Class {
            name,
            parent,
            constructor,
            members,
        }))
    }

    /// Whether the word just read is the whole name of a class member.
    fn ends_member_name(&self) -> bool {
        self.is("(") || self.is("=") || self.is(";") || self.is("}")
    }

    fn class_member(
        &mut self,
        derived: bool,
        constructor: &mut Option<Arc<Function>>,
        members: &mut Vec<ClassMember>,
    ) -> Parsed<()> {
        let mut is_static = false;
        let mut word = self.word().map(str::to_owned);
        let mut key = self.member_key()?;
        if word.as_deref() == Some("static") && !self.ends_member_name() {
            is_static = true;
            if self.is("{") {
                return self.unsupported("`static` blocks are");
            }
            word = self.word().map(str::to_owned);
            key = self.member_key()?;
        }
        let mut accessor = None;
        let mut is_async = false;
        let at = self.current.at;
        match word.as_deref() {
            Some(word @ ("get" | "set")) if !self.ends_member_name() => {
                accessor = Some(word == "set");
                key = self.member_key()?;
            }
            Some("async") if !self.ends_member_name() && !self.current.newline_before => {
                is_async = true;
                key = self.member_key()?;
            }
            _ => {}
        }
        let named = |wanted: &str| matches!(&key, Key::Fixed(k) if **k == *text(wanted));
        let is_constructor = !is_static && named("constructor");
        if self.is("(") {
            if is_constructor {
                if accessor.is_some() || is_async || constructor.is_some() {
                    return self.fail("a class has one constructor, which is a method");
                }
                self.method = Some(derived);
                *constructor = Some(self.function(None, false)?);
                return Ok(());
            }
            if is_static && named("prototype") {
                return self.fail("a static member cannot be called `prototype`");
            }
            self.method = Some(false);
            if let Key::Private(name) = &key {
                let as_what = match accessor {
                    None => Declared::Whole,
                    Some(false) => Declared::Get,
                    Some(true) => Declared::Set,
                };
                self.declare_private(name, as_what, is_static, at)?;
            }
            let function = self.function(None, is_async)?;
            let kind = match accessor {
                None => MemberKind::Method(function),
                Some(set) => {
                    if function.parameters.len() != usize::from(set) || function.rest.is_some() {
                        return self.fail("a getter takes no parameter and a setter one");
                    }
                    if set {
                        MemberKind::Set(function)
                    } else {
                        MemberKind::Get(function)
                    }
                }
            };
            members.push(ClassMember {
                is_static,
                key,
                kind,
            });
            return Ok(());
        }
        if accessor.is_some() || is_async || named("constructor") {
            return self.fail("expected `(`");
        }
        if let Key::Private(name) = &key {
            self.declare_private(name, Declared::Whole, is_static, at)?;
        }
        let kind = MemberKind::Field(self.field()?);
        self.semicolon()?;
        members.push(ClassMember {
            is_static,
            key,
            kind,
        });
        Ok(())
    }

    fn member_key(&mut self) -> Parsed<Key> {
        if self.is("#") {
            let name = self.private_name()?;
            if &*name == "#constructor" {
                return self.fail("nothing can be called `#constructor`");
            }
            return Ok(Key::Private(name));
        }
        Ok(self.key()?.0)
    }

    /// From a `#`, the name with it.
    fn private_name(&mut self) -> Parsed<Name> {
        let hash = self.current.at;
        self.advance()?;
        match &self.current.token {
            // Nothing may come between the two.
            Token::Name(word) if self.current.at == hash + 1 => {
                let name: Name = format!("#{word}").into();
                self.advance()?;
                Ok(name)
            }
            _ => self.unexpected(),
        }
    }

    /// A private name used to reach something.
    fn use_private(&mut self) -> Parsed<Name> {
        let at = self.current.at;
        let name = self.private_name()?;
        let Some(privates) = self.privates.last_mut() else {
            let message = format!("`{name}` is only for inside a class that declares it");
            return Err(self.lexer.error(at, message, false));
        };
        privates.used.push((name.clone(), at));
        Ok(name)
    }

    fn declare_private(
        &mut self,
        name: &Name,
        as_what: Declared,
        is_static: bool,
        at: usize,
    ) -> Parsed<()> {
        let Some(privates) = self.privates.last_mut() else {
            return Ok(());
        };
        let now = match privates.declared.get(name) {
            None => as_what,
            // A getter and a setter make one of the two.
            Some(&(Declared::Get, was)) if as_what == Declared::Set && was == is_static => {
                Declared::Whole
            }
            Some(&(Declared::Set, was)) if as_what == Declared::Get && was == is_static => {
                Declared::Whole
            }
            Some(_) => {
                let message = format!("`{name}` is declared twice");
                return Err(self.lexer.error(at, message, false));
            }
        };
        privates.declared.insert(name.clone(), (now, is_static));
        Ok(())
    }

    /// At the end of a class: what it used and did not declare has to be
    /// declared by a class around it.
    fn leave_privates(&mut self) -> Parsed<()> {
        let Some(privates) = self.privates.pop() else {
            return Ok(());
        };
        for (name, at) in privates.used {
            if privates.declared.contains_key(&name) {
                continue;
            }
            match self.privates.last_mut() {
                Some(around) => around.used.push((name, at)),
                None => {
                    let message = format!("`{name}` is not declared by a class around it");
                    return Err(self.lexer.error(at, message, false));
                }
            }
        }
        Ok(())
    }

    /// What a field starts as, as a function that returns it.
    fn field(&mut self) -> Parsed<Arc<Function>> {
        let outside = self.enter_function();
        let line = self.current.line;
        let value = if self.eat("=")? {
            let around = std::mem::replace(
                &mut self.allowed,
                Allowed {
                    super_member: true,
                    ..Allowed::default()
                },
            );
            let value = self.assignment()?;
            self.allowed = around;
            Some(value)
        } else {
            None
        };
        let inside = self.leave_function(outside);
        Ok(Arc::new(Function {
            name: None,
            parameters: Vec::new(),
            rest: None,
            body: vec![Stmt {
                kind: StmtKind::Return(value),
                line,
            }],
            arrow: false,
            vars: inside.vars,
            strict: true,
            uses_arguments: false,
            method: true,
            is_async: false,
        }))
    }

    /// `super` and what has to follow it.
    fn super_expression(&mut self) -> Parsed<Expr> {
        self.advance()?;
        if self.is("(") && self.allowed.super_call {
            return Ok(Expr::SuperCall(self.arguments()?));
        }
        if self.allowed.super_member {
            if self.eat(".")? {
                let name = self.property_name()?;
                return Ok(Expr::SuperMember(MemberKey::Name(text(&name))));
            }
            if self.eat("[")? {
                let before = self.awaited;
                let key = self.bracketed(Self::expression)?;
                self.no_await_since(before, "`await` in the key of `super[…]` is")?;
                self.expect("]")?;
                return Ok(Expr::SuperMember(MemberKey::Computed(Box::new(key))));
            }
        }
        self.unsupported("`super` in this place is")
    }

    /// Starts gathering the facts of a new function, returning those of what is
    /// around it.
    fn enter_function(&mut self) -> Facts {
        let inside = Facts {
            strict: self.facts.strict,
            ..Facts::default()
        };
        std::mem::replace(&mut self.facts, inside)
    }

    fn leave_function(&mut self, outside: Facts) -> Facts {
        std::mem::replace(&mut self.facts, outside)
    }

    fn function_body(
        &mut self,
        (super_member, super_call): (bool, bool),
        awaits: bool,
    ) -> Parsed<Vec<Stmt>> {
        let inside = Allowed {
            in_function: true,
            super_member,
            super_call,
            awaits,
            ..Allowed::default()
        };
        let outside = std::mem::replace(&mut self.allowed, inside);
        // Labels do not reach into a function.
        let labels = std::mem::take(&mut self.labels);
        self.expect("{")?;
        let mut body = Vec::new();
        let mut prologue = true;
        while !self.is("}") {
            if self.current.token == Token::End {
                return self.unexpected();
            }
            body.push(self.statement()?);
            self.directive(&body, &mut prologue);
        }
        self.labels = labels;
        self.allowed = outside;
        self.advance()?;
        Ok(body)
    }

    /// An arrow function, from its `=>`.
    fn arrow(
        &mut self,
        parameters: Vec<Element>,
        rest: Option<Pattern>,
        is_async: bool,
    ) -> Parsed<Expr> {
        let awaited = self.awaited;
        let outside = self.enter_function();
        self.expect("=>")?;
        let body = if self.is("{") {
            self.function_body((self.allowed.super_member, false), is_async)?
        } else {
            let line = self.current.line;
            let around = self.allowed;
            self.allowed.in_function = true;
            self.allowed.super_call = false;
            self.allowed.awaits = is_async;
            let value = self.assignment()?;
            self.allowed = around;
            vec![Stmt {
                kind: StmtKind::Return(Some(value)),
                line,
            }]
        };
        let inside = self.leave_function(outside);
        self.awaited = awaited;
        // An arrow's `arguments` are those of what is around it.
        self.facts.arguments |= inside.arguments;
        Ok(Expr::Function(Arc::new(Function {
            name: None,
            parameters,
            rest,
            body,
            arrow: true,
            vars: inside.vars,
            strict: inside.strict,
            uses_arguments: false,
            method: false,
            is_async,
        })))
    }

    fn expression(&mut self) -> Parsed<Expr> {
        let first = self.assignment()?;
        if !self.is(",") {
            return Ok(first);
        }
        let mut list = vec![first];
        while self.eat(",")? {
            list.push(self.assignment()?);
        }
        Ok(Expr::Sequence(list))
    }

    fn assignment(&mut self) -> Parsed<Expr> {
        self.nested(Self::assignment_inner)
    }

    fn assignment_inner(&mut self) -> Parsed<Expr> {
        // Arrow functions can only start an expression, so they are looked for
        // here. What turns out not to be one is handed on as its first part.
        let before = self.awaited;
        let first = if self.is("(") {
            match self.opened()? {
                Opened::Arrow(arrow) => return Ok(arrow),
                Opened::Value(value) => Some(value),
            }
        } else if let Some(name) = self.identifier() {
            self.advance()?;
            let same_line = !self.current.newline_before;
            if same_line && self.is("=>") {
                let parameter = Element {
                    pattern: Pattern::Name(name),
                    default: None,
                };
                return self.arrow(vec![parameter], None, false);
            }
            let operand = matches!(
                self.current.token,
                Token::Name(_) | Token::Number(_) | Token::String(_)
            ) && !matches!(self.word(), Some("in" | "instanceof" | "of"));
            if same_line && &*name == "async" && self.word() == Some("function") {
                Some(self.function_expression(true)?)
            } else if same_line && operand && &*name == "async" && self.identifier().is_some() {
                // `async x => …`
                let parameter = Element {
                    pattern: Pattern::Name(self.binding()?),
                    default: None,
                };
                if !self.is("=>") || self.current.newline_before {
                    return self.fail("expected `=>`");
                }
                return self.arrow(vec![parameter], None, true);
            } else if same_line && operand && matches!(&*name, "await" | "yield") {
                return self.unsupported("generators, and `await` outside `async` functions, are");
            } else {
                Some(Expr::Name(name))
            }
        } else {
            None
        };
        let left = self.conditional(first)?;
        if self.is("=>") {
            // `async (…) =>` has been read as a call of something `async`.
            return match left {
                Expr::Call {
                    callee,
                    arguments,
                    optional: false,
                } if *callee == Expr::Name("async".into()) && !self.current.newline_before => {
                    self.no_await_since(before, "`await` in parameters is")?;
                    self.async_arrow(arguments)
                }
                _ => self.unexpected(),
            };
        }
        let Some(op) = assign_op(&self.current.token) else {
            return Ok(left);
        };
        if matches!(left, Expr::SuperMember(_)) {
            return self.unsupported("assigning to `super` is");
        }
        if !is_target(&left) {
            if !matches!(left, Expr::Array(_) | Expr::Object(_)) || op != AssignOp::Set {
                return self.fail("this cannot be assigned to");
            }
            self.no_await_since(before, "`await` in a pattern is")?;
            self.advance()?;
            let pattern = self.pattern_of(left, false)?;
            let value = self.assignment()?;
            return Ok(Expr::Destructure {
                pattern: Box::new(pattern),
                value: Box::new(value),
            });
        }
        self.advance()?;
        let value = self.assignment()?;
        Ok(Expr::Assign {
            op,
            target: Box::new(left),
            value: Box::new(value),
        })
    }

    /// An `async` arrow, from its `=>`, with what was read as arguments.
    fn async_arrow(&mut self, mut arguments: Vec<Item>) -> Parsed<Expr> {
        let rest = match arguments.pop() {
            Some(Item {
                value,
                spread: true,
            }) => Some(self.pattern_of(value, true)?),
            other => {
                arguments.extend(other);
                None
            }
        };
        if arguments.iter().any(|item| item.spread) {
            return self.fail("a rest parameter comes last");
        }
        let items = arguments.into_iter().map(|item| item.value).collect();
        let parameters = self.parameters(items)?;
        self.arrow(parameters, rest, true)
    }

    /// A `(` that starts an expression: parameters of an arrow, or a value.
    fn opened(&mut self) -> Parsed<Opened> {
        self.expect("(")?;
        let no_in = std::mem::replace(&mut self.allowed.no_in, false);
        let mut items = Vec::new();
        let mut trailing = false;
        while !self.eat(")")? {
            if self.eat("...")? {
                let rest = self.pattern()?;
                self.expect(")")?;
                self.allowed.no_in = no_in;
                let parameters = self.parameters(items)?;
                return Ok(Opened::Arrow(self.arrow(parameters, Some(rest), false)?));
            }
            items.push(self.assignment()?);
            if !self.eat(",")? {
                self.expect(")")?;
                break;
            }
            trailing = self.is(")");
        }
        self.allowed.no_in = no_in;
        if self.is("=>") && !self.current.newline_before {
            let parameters = self.parameters(items)?;
            return Ok(Opened::Arrow(self.arrow(parameters, None, false)?));
        }
        if trailing || items.is_empty() {
            return self.fail("expected `=>`");
        }
        let value = match items.len() {
            1 => items.remove(0),
            _ => Expr::Sequence(items),
        };
        Ok(Opened::Value(value))
    }

    /// Reads what was parsed as expressions as the parameters of an arrow.
    fn parameters(&mut self, items: Vec<Expr>) -> Parsed<Vec<Element>> {
        let parameter = |item| self.element_of(item, true);
        items.into_iter().map(parameter).collect()
    }

    fn conditional(&mut self, first: Option<Expr>) -> Parsed<Expr> {
        let test = self.binary(1, first)?;
        if !self.eat("?")? {
            return Ok(test);
        }
        let then = self.bracketed(Self::assignment)?;
        self.expect(":")?;
        let other = self.assignment()?;
        Ok(Expr::Conditional {
            test: Box::new(test),
            then: Box::new(then),
            other: Box::new(other),
        })
    }

    /// Operators binding at least as tightly as `least`.
    fn binary(&mut self, least: u8, first: Option<Expr>) -> Parsed<Expr> {
        let private = first.is_none() && least <= 7 && self.is("#") && !self.allowed.no_in;
        let mut left = if private {
            self.private_in()?
        } else {
            self.unary(first)?
        };
        while let Some((op, binding)) = infix(&self.current.token) {
            let ruled_out = self.allowed.no_in && self.word() == Some("in");
            if binding < least || ruled_out {
                break;
            }
            self.advance()?;
            let so_far = std::mem::replace(&mut self.height, 0);
            // `**` groups from the right, the rest from the left.
            let right = if matches!(op, Infix::Binary(BinaryOp::Power)) {
                self.nested(|parser| parser.binary(binding, None))?
            } else {
                self.binary(binding + 1, None)?
            };
            self.height = self.height.max(so_far);
            self.taller()?;
            let (l, r) = (Box::new(left), Box::new(right));
            left = match op {
                Infix::Binary(op) => Expr::Binary {
                    op,
                    left: l,
                    right: r,
                },
                Infix::Logical(op) => Expr::Logical {
                    op,
                    left: l,
                    right: r,
                },
            };
        }
        Ok(left)
    }

    /// `#name in object`, from the `#`.
    fn private_in(&mut self) -> Parsed<Expr> {
        let name = self.use_private()?;
        self.expect_word("in")?;
        let object = self.nested(|parser| parser.binary(8, None))?;
        Ok(Expr::PrivateIn {
            name,
            object: Box::new(object),
        })
    }

    /// The `++` or `--` here, if there is one.
    fn step(&self) -> Option<bool> {
        match self.current.token {
            Token::Punct("++") => Some(true),
            Token::Punct("--") => Some(false),
            _ => None,
        }
    }

    fn update(&self, increment: bool, prefix: bool, target: Expr) -> Parsed<Expr> {
        if !is_target(&target) {
            return self.fail("this cannot be counted up or down");
        }
        Ok(Expr::Update {
            increment,
            prefix,
            target: Box::new(target),
        })
    }

    fn unary(&mut self, first: Option<Expr>) -> Parsed<Expr> {
        if first.is_none() {
            if self.allowed.awaits && self.word() == Some("await") {
                self.advance()?;
                let value = self.nested(|parser| parser.unary(None))?;
                if self.is("**") {
                    return self.fail("put brackets around one side of `**`");
                }
                self.awaited += 1;
                return Ok(Expr::Await(Box::new(value)));
            }
            let op = match &self.current.token {
                Token::Punct("-") => Some(UnaryOp::Minus),
                Token::Punct("+") => Some(UnaryOp::Plus),
                Token::Punct("!") => Some(UnaryOp::Not),
                Token::Punct("~") => Some(UnaryOp::BitNot),
                Token::Name(word) => match &**word {
                    "typeof" => Some(UnaryOp::TypeOf),
                    "void" => Some(UnaryOp::Void),
                    "delete" => Some(UnaryOp::Delete),
                    _ => None,
                },
                _ => None,
            };
            if let Some(op) = op {
                self.advance()?;
                let before = self.awaited;
                let value = self.nested(|parser| parser.unary(None))?;
                if op == UnaryOp::Delete {
                    if deletes_private(&value) {
                        return self.fail("a private member cannot be deleted");
                    }
                    self.no_await_since(before, "`await` in what is deleted is")?;
                }
                if self.is("**") {
                    return self.fail("put brackets around one side of `**`");
                }
                return Ok(Expr::Unary {
                    op,
                    value: Box::new(value),
                });
            }
            if let Some(increment) = self.step() {
                self.advance()?;
                let target = self.nested(|parser| parser.unary(None))?;
                return self.update(increment, true, target);
            }
        }
        let value = self.postfix(first)?;
        match self.step() {
            Some(increment) if !self.current.newline_before => {
                let updated = self.update(increment, false, value)?;
                self.advance()?;
                Ok(updated)
            }
            _ => Ok(value),
        }
    }

    fn postfix(&mut self, first: Option<Expr>) -> Parsed<Expr> {
        let start = match first {
            Some(first) => first,
            None if self.word() == Some("new") => self.new_expression()?,
            None => self.primary()?,
        };
        self.suffixes(start, true)
    }

    /// Members and, if `calls`, calls after a value.
    fn suffixes(&mut self, mut value: Expr, calls: bool) -> Parsed<Expr> {
        let mut chain_may_stop = false;
        loop {
            let object = |value| Box::new(value);
            let optional = calls && self.eat("?.")?;
            chain_may_stop |= optional;
            value = if calls && self.is("(") {
                let arguments = self.arguments()?;
                Expr::Call {
                    callee: object(value),
                    arguments,
                    optional,
                }
            } else if self.eat("[")? {
                let key = self.bracketed(Self::expression)?;
                self.expect("]")?;
                Expr::Member {
                    object: object(value),
                    key: MemberKey::Computed(Box::new(key)),
                    optional,
                }
            } else if optional || self.eat(".")? {
                let key = if self.is("#") {
                    MemberKey::Private(self.use_private()?)
                } else {
                    MemberKey::Name(text(&self.property_name()?))
                };
                Expr::Member {
                    object: object(value),
                    key,
                    optional,
                }
            } else if let Token::Template(first) = &self.current.token {
                if chain_may_stop {
                    return self.fail("a tagged template cannot follow `?.`");
                }
                let first = (**first).clone();
                self.tagged(value, first)?
            } else {
                break;
            };
            self.taller()?;
        }
        Ok(if chain_may_stop {
            Expr::OptionalChain(Box::new(value))
        } else {
            value
        })
    }

    /// Any word, reserved or not, names a property.
    fn property_name(&mut self) -> Parsed<Name> {
        let Token::Name(name) = &self.current.token else {
            return self.unexpected();
        };
        let name = name.clone();
        self.advance()?;
        Ok(name)
    }

    fn new_expression(&mut self) -> Parsed<Expr> {
        self.nested(|parser| {
            parser.advance()?;
            if parser.is(".") {
                return parser.unsupported("`new.target` is");
            }
            let callee = if parser.word() == Some("new") {
                parser.new_expression()?
            } else {
                parser.primary()?
            };
            if matches!(callee, Expr::Import(_)) {
                return parser.fail("`new` cannot be used on `import()`");
            }
            // Members belong to what is made; a `(` is its arguments.
            let callee = parser.suffixes(callee, false)?;
            let arguments = if parser.is("(") {
                parser.arguments()?
            } else {
                Vec::new()
            };
            Ok(Expr::New {
                callee: Box::new(callee),
                arguments,
            })
        })
    }

    fn item(&mut self) -> Parsed<Item> {
        let spread = self.eat("...")?;
        let value = self.assignment()?;
        Ok(Item { value, spread })
    }

    fn arguments(&mut self) -> Parsed<Vec<Item>> {
        self.expect("(")?;
        self.bracketed(|parser| {
            let mut arguments = Vec::new();
            while !parser.is(")") {
                arguments.push(parser.item()?);
                if !parser.eat(",")? {
                    break;
                }
            }
            parser.expect(")")?;
            Ok(arguments)
        })
    }

    fn primary(&mut self) -> Parsed<Expr> {
        let value = match &self.current.token {
            Token::Number(value) => Expr::Number(*value),
            Token::String(value) => Expr::String(value.clone()),
            Token::Template(first) => {
                let first = (**first).clone();
                return self.template(first);
            }
            Token::Punct("(") => {
                self.advance()?;
                let value = self.bracketed(Self::expression)?;
                self.expect(")")?;
                return Ok(value);
            }
            Token::Punct("[") => return self.array(),
            Token::Punct("{") => return self.object(),
            Token::Punct("/" | "/=") => {
                let (pattern, flags) = self.lexer.regexp(self.current.at)?;
                Expr::RegExp {
                    pattern: pattern.into(),
                    flags: flags.into(),
                }
            }
            Token::Punct("@") => return self.unsupported("decorators are"),
            Token::Name(word) => match &**word {
                "true" => Expr::Boolean(true),
                "false" => Expr::Boolean(false),
                "null" => Expr::Null,
                "this" => Expr::This,
                "function" => return self.function_expression(false),
                // After another operator: `!async function () {}`.
                "async" if self.before_function()? => {
                    self.advance()?;
                    return self.function_expression(true);
                }
                "class" => return self.class_expression(),
                "super" => return self.super_expression(),
                "import" => return self.import_expression(),
                word if RESERVED.contains(&word) => return self.unexpected(),
                _ => Expr::Name(word.clone()),
            },
            _ => return self.unexpected(),
        };
        self.advance()?;
        Ok(value)
    }

    /// `import(address)` or `import.meta`.
    fn import_expression(&mut self) -> Parsed<Expr> {
        self.advance()?;
        if self.eat(".")? {
            if self.word() != Some("meta") {
                return self.unexpected();
            }
            if self.links.is_none() {
                return self.fail("`import.meta` is only for modules");
            }
            self.advance()?;
            return Ok(Expr::ImportMeta);
        }
        self.expect("(")?;
        let address = self.bracketed(Self::assignment)?;
        if self.eat(",")? && !self.is(")") {
            return self.unsupported("options of `import()` are");
        }
        self.expect(")")?;
        Ok(Expr::Import(Box::new(address)))
    }

    fn function_expression(&mut self, is_async: bool) -> Parsed<Expr> {
        self.advance()?;
        if self.is("*") {
            return self.unsupported("generators are");
        }
        let name = self.identifier();
        if name.is_some() {
            self.advance()?;
        }
        Ok(Expr::Function(self.function(name, is_async)?))
    }

    fn class_expression(&mut self) -> Parsed<Expr> {
        self.advance()?;
        let name = self.identifier().filter(|name| &**name != "extends");
        if name.is_some() {
            self.advance()?;
        }
        Ok(Expr::Class(self.class(name)?))
    }

    /// The pieces of a template and the values between them, from its first
    /// piece.
    fn template_parts(&mut self, first: Piece) -> Parsed<(Vec<Piece>, Vec<Expr>)> {
        let mut done = first.last;
        let mut pieces = vec![first];
        let mut values = Vec::new();
        while !done {
            self.advance()?;
            values.push(self.bracketed(Self::expression)?);
            if !self.is("}") {
                return self.fail("expected `}`");
            }
            // The lexer is just past the `}`, where the text goes on.
            let Token::Template(piece) = self.lexer.template_piece()? else {
                return self.unexpected();
            };
            done = piece.last;
            pieces.push(*piece);
        }
        self.advance()?;
        Ok((pieces, values))
    }

    fn template(&mut self, first: Piece) -> Parsed<Expr> {
        let (pieces, values) = self.template_parts(first)?;
        let pieces = pieces.into_iter().map(|piece| piece.cooked);
        Ok(Expr::Template {
            pieces: pieces.collect::<Result<_, _>>()?,
            values,
        })
    }

    fn tagged(&mut self, tag: Expr, first: Piece) -> Parsed<Expr> {
        let (pieces, values) = self.template_parts(first)?;
        let strings = TemplateStrings {
            cooked: pieces.iter().map(|p| p.cooked.clone().ok()).collect(),
            raw: pieces.into_iter().map(|p| p.raw).collect(),
        };
        Ok(Expr::TaggedTemplate {
            tag: Box::new(tag),
            strings: Arc::new(strings),
            values,
        })
    }

    fn array(&mut self) -> Parsed<Expr> {
        self.expect("[")?;
        self.bracketed(|parser| {
            let mut elements = Vec::new();
            while !parser.eat("]")? {
                if parser.eat(",")? {
                    elements.push(None);
                    continue;
                }
                elements.push(Some(parser.item()?));
                if !parser.eat(",")? {
                    parser.expect("]")?;
                    break;
                }
            }
            Ok(Expr::Array(elements))
        })
    }

    fn object(&mut self) -> Parsed<Expr> {
        self.expect("{")?;
        self.bracketed(|parser| {
            let mut properties = Vec::new();
            while !parser.eat("}")? {
                properties.push(parser.property()?);
                if !parser.eat(",")? {
                    parser.expect("}")?;
                    break;
                }
            }
            Ok(Expr::Object(properties))
        })
    }

    /// The key of a property, and the variable it names if written alone.
    fn key(&mut self) -> Parsed<(Key, Option<Name>)> {
        let key = match &self.current.token {
            Token::Name(word) => {
                let key = Key::Fixed(text(word));
                let shorthand = self.identifier();
                self.advance()?;
                return Ok((key, shorthand));
            }
            Token::String(value) => Key::Fixed(value.clone()),
            // Turned into a name when the object is made.
            Token::Number(value) => Key::Computed(Box::new(Expr::Number(*value))),
            Token::Punct("[") => {
                self.advance()?;
                let key = self.assignment()?;
                self.expect("]")?;
                return Ok((Key::Computed(Box::new(key)), None));
            }
            Token::Punct("*") => return self.unsupported("generators are"),
            _ => return self.unexpected(),
        };
        self.advance()?;
        Ok((key, None))
    }

    fn property(&mut self) -> Parsed<Property> {
        if self.eat("...")? {
            return Ok(Property::Spread(self.assignment()?));
        }
        let word = self.word().map(str::to_owned);
        let (mut key, shorthand) = self.key()?;
        // `get`, `set` and `async` are keys themselves unless a key follows.
        let another_key = matches!(
            self.current.token,
            Token::Name(_) | Token::String(_) | Token::Number(_) | Token::Punct("[")
        );
        match word.as_deref() {
            Some(word @ ("get" | "set")) if another_key => {
                let set = word == "set";
                key = self.key()?.0;
                let function = self.function(None, false)?;
                let wanted = usize::from(set);
                if function.parameters.len() != wanted || function.rest.is_some() {
                    return self.fail("a getter takes no parameter and a setter one");
                }
                return Ok(Property::Accessor { key, set, function });
            }
            Some("async") if another_key && !self.current.newline_before => {
                key = self.key()?.0;
                if !self.is("(") {
                    return self.unexpected();
                }
                let value = Expr::Function(self.function(None, true)?);
                return Ok(Property::Pair { key, value });
            }
            _ => {}
        }
        let value = if self.eat(":")? {
            self.assignment()?
        } else if self.is("(") {
            Expr::Function(self.function(None, false)?)
        } else if let Some(name) = shorthand.clone()
            && self.is("=")
        {
            self.covers.push(self.current.at);
            self.advance()?;
            let value = self.assignment()?;
            return Ok(Property::Default { name, value });
        } else {
            match shorthand {
                Some(name) => Expr::Name(name),
                None => return self.unexpected(),
            }
        };
        Ok(Property::Pair { key, value })
    }
}
