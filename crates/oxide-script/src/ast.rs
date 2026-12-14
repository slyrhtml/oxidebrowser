//! The syntax tree.

use std::sync::Arc;

/// An identifier or property name.
pub type Name = Arc<str>;
/// The value of a string, in UTF-16 code units as the language counts them. It
/// may hold half a surrogate pair, which Rust's `str` cannot.
pub type Text = Arc<[u16]>;

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub body: Vec<Stmt>,
    /// The names declared with `var` anywhere outside functions.
    pub vars: Vec<Name>,
    /// Whether it starts with `"use strict"`.
    pub strict: bool,
}

/// A module: its statements, and what it takes from and gives to others.
#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub body: Program,
    /// What it imports from, as written: each once, in the order first named.
    pub requests: Vec<Name>,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
}

/// A name a module takes from another.
#[derive(Debug, Clone, PartialEq)]
pub struct Import {
    /// Which of the requests it is taken from.
    pub from: usize,
    /// What it is called there, or `None` for `* as local`: all of it.
    pub name: Option<Name>,
    /// What it is called here.
    pub local: Name,
    pub line: u32,
}

/// A name, or names, that a module gives to those that import it.
#[derive(Debug, Clone, PartialEq)]
pub enum Export {
    /// One of the module's own, under the name `name`. `export default value`
    /// gives the value a name no script can write.
    Local { name: Name, local: Name },
    /// `export { import as name } from "…"`
    Indirect {
        name: Name,
        from: usize,
        import: Name,
        line: u32,
    },
    /// `export * as name from "…"`
    Namespace { name: Name, from: usize },
    /// `export * from "…"`
    Star { from: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    /// The line it starts on, for errors met while running.
    pub line: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeclKind {
    Var,
    Let,
    Const,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Declarator {
    pub pattern: Pattern,
    pub value: Option<Expr>,
}

/// What a value is given to: one name, or several taken out of it.
#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    Name(Name),
    /// A member, which only assignment can give to.
    Member(Box<Expr>),
    /// `[a, , b = 1, ...c]`; `None` is a hole.
    Array {
        elements: Vec<Option<Element>>,
        rest: Option<Box<Pattern>>,
    },
    /// `{ a, b: c = 1, ...d }`
    Object {
        properties: Vec<(Key, Element)>,
        rest: Option<Box<Pattern>>,
    },
}

/// A pattern with what it gets if there is nothing for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub pattern: Pattern,
    pub default: Option<Expr>,
}

impl Pattern {
    /// Calls `each` with every name the pattern gives a value to.
    pub(crate) fn names(&self, each: &mut impl FnMut(&Name)) {
        match self {
            Pattern::Name(name) => each(name),
            Pattern::Member(_) => {}
            Pattern::Array { elements, rest } => {
                for element in elements.iter().flatten() {
                    element.pattern.names(each);
                }
                if let Some(rest) = rest {
                    rest.names(each);
                }
            }
            Pattern::Object { properties, rest } => {
                for (_, element) in properties {
                    element.pattern.names(each);
                }
                if let Some(rest) = rest {
                    rest.names(each);
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum StmtKind {
    Expr(Expr),
    Declare(DeclKind, Vec<Declarator>),
    /// A function declaration; the function has a name.
    Function(Arc<Function>),
    /// A class declaration; the class has a name.
    Class(Arc<Class>),
    /// `export default value;`, which keeps the value for those who import it.
    ExportDefault(Expr),
    Return(Option<Expr>),
    If {
        test: Expr,
        then: Box<Stmt>,
        other: Option<Box<Stmt>>,
    },
    /// `for (init; test; update)`.
    For {
        init: Option<Box<Stmt>>,
        test: Option<Expr>,
        update: Option<Expr>,
        body: Box<Stmt>,
    },
    /// `for (… in …)` and `for (… of …)`.
    ForEach {
        /// `false` for `in`.
        of: bool,
        /// `None` if the target is not declared here.
        declared: Option<DeclKind>,
        target: Pattern,
        object: Expr,
        body: Box<Stmt>,
    },
    While {
        test: Expr,
        body: Box<Stmt>,
    },
    DoWhile {
        body: Box<Stmt>,
        test: Expr,
    },
    /// With the label of what to leave, if written.
    Break(Option<Name>),
    Continue(Option<Name>),
    Labelled {
        label: Name,
        body: Box<Stmt>,
    },
    Throw(Expr),
    Try {
        block: Vec<Stmt>,
        handler: Option<Catch>,
        finalizer: Option<Vec<Stmt>>,
    },
    Switch {
        value: Expr,
        cases: Vec<Case>,
    },
    Block(Vec<Stmt>),
    Empty,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Catch {
    pub parameter: Option<Pattern>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Case {
    /// `None` for `default`.
    pub test: Option<Expr>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub name: Option<Name>,
    pub parameters: Vec<Element>,
    pub rest: Option<Pattern>,
    /// An arrow with an expression for a body returns it.
    pub body: Vec<Stmt>,
    /// Arrows take `this` and `arguments` from around them.
    pub arrow: bool,
    /// The names declared with `var` anywhere in the body, inner functions
    /// left out.
    pub vars: Vec<Name>,
    /// Whether it, or what is around it, says `"use strict"`.
    pub strict: bool,
    /// Whether `arguments` is mentioned, here or in an arrow inside. It may say
    /// so when it is only a property of that name.
    pub uses_arguments: bool,
    /// A method of a class, which `new` cannot be used on.
    pub method: bool,
    /// Written `async`: it gives a promise, and may `await`.
    pub is_async: bool,
}

/// `class Name extends Parent { … }`
#[derive(Debug, Clone, PartialEq)]
pub struct Class {
    pub name: Option<Name>,
    pub parent: Option<Expr>,
    /// One is made for a class that writes none.
    pub constructor: Arc<Function>,
    /// Everything but the constructor, in the order written.
    pub members: Vec<ClassMember>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClassMember {
    pub is_static: bool,
    pub key: Key,
    pub kind: MemberKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MemberKind {
    Method(Arc<Function>),
    Get(Arc<Function>),
    Set(Arc<Function>),
    /// The function returns what the field starts as, with the object it is on
    /// for `this`.
    Field(Arc<Function>),
}

/// An element of an array or an argument, perhaps written `...value`.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub value: Expr,
    pub spread: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    Fixed(Text),
    Computed(Box<Expr>),
    /// `#name`, which only a member of a class has. The `#` is part of it.
    Private(Name),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Property {
    Pair {
        key: Key,
        value: Expr,
    },
    /// `get key() {}`, or with `set`, `set key(value) {}`.
    Accessor {
        key: Key,
        set: bool,
        function: Arc<Function>,
    },
    Spread(Expr),
    /// `{ a = 1 }`, which is only part of a pattern. A parsed script has none
    /// left.
    Default {
        name: Name,
        value: Expr,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Minus,
    Plus,
    Not,
    BitNot,
    TypeOf,
    Void,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Power,
    Equal,
    NotEqual,
    StrictEqual,
    StrictNotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    In,
    InstanceOf,
    ShiftLeft,
    ShiftRight,
    ShiftRightUnsigned,
    BitAnd,
    BitOr,
    BitXor,
}

/// Operators that may leave their right side alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogicalOp {
    And,
    Or,
    /// `??`
    Coalesce,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Set,
    Apply(BinaryOp),
    /// `&&=`, `||=` and `??=`.
    Logical(LogicalOp),
}

#[derive(Debug, Clone, PartialEq)]
pub enum MemberKey {
    /// `object.name`.
    Name(Text),
    Computed(Box<Expr>),
    /// `object.#name`, with the `#`.
    Private(Name),
}

/// The text of a tagged template: one more than it has values.
#[derive(Debug, Clone, PartialEq)]
pub struct TemplateStrings {
    /// `None` where an escape stands for nothing.
    pub cooked: Vec<Option<Text>>,
    pub raw: Vec<Text>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Number(f64),
    String(Text),
    /// There is one more piece of text than there are values.
    Template {
        pieces: Vec<Text>,
        values: Vec<Expr>,
    },
    /// `` tag`a${b}c` ``
    TaggedTemplate {
        tag: Box<Expr>,
        /// Shared, and so the same every time this place is run.
        strings: Arc<TemplateStrings>,
        values: Vec<Expr>,
    },
    /// `#name in object`
    PrivateIn {
        name: Name,
        object: Box<Expr>,
    },
    Boolean(bool),
    Null,
    This,
    Name(Name),
    /// A regular expression literal, as written. The pattern is checked
    /// when it is evaluated.
    RegExp {
        pattern: Arc<str>,
        flags: Arc<str>,
    },
    /// `None` is a hole.
    Array(Vec<Option<Item>>),
    Object(Vec<Property>),
    Function(Arc<Function>),
    Class(Arc<Class>),
    /// `super(…)`, in the constructor of a class that extends another.
    SuperCall(Vec<Item>),
    /// `super.name`, in a class.
    SuperMember(MemberKey),
    Unary {
        op: UnaryOp,
        value: Box<Expr>,
    },
    /// `++` and `--`.
    Update {
        increment: bool,
        prefix: bool,
        target: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Logical {
        op: LogicalOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Assign {
        op: AssignOp,
        /// A name or a member.
        target: Box<Expr>,
        value: Box<Expr>,
    },
    Conditional {
        test: Box<Expr>,
        then: Box<Expr>,
        other: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        arguments: Vec<Item>,
        /// Written `?.(`.
        optional: bool,
    },
    New {
        callee: Box<Expr>,
        arguments: Vec<Item>,
    },
    Member {
        object: Box<Expr>,
        key: MemberKey,
        /// Written `?.`.
        optional: bool,
    },
    /// A chain with `?.` in it, all of which is skipped when one finds
    /// nothing.
    OptionalChain(Box<Expr>),
    /// `[a, b] = value` and `({ a } = value)`.
    Destructure {
        pattern: Box<Pattern>,
        value: Box<Expr>,
    },
    /// `await value`, in an `async` function.
    Await(Box<Expr>),
    /// `import(address)`
    Import(Box<Expr>),
    /// `import.meta`, in a module.
    ImportMeta,
    /// The comma operator.
    Sequence(Vec<Expr>),
}
