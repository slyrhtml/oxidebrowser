//! Turns a pattern's tree into the instructions the matcher follows.
//!
//! The program grows with the pattern, not with the counts in it: `a{1000}` is
//! one instruction. Lookbehind is compiled to run backwards, as the standard
//! has it.

use super::parse::{Class, Node, Pattern};

/// What consumes one character.
#[derive(Debug, Clone, Copy)]
pub(super) enum Single {
    Char(u32),
    /// `.`
    Any,
    /// Its place among the program's classes.
    Class(usize),
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Inst {
    One {
        single: Single,
        back: bool,
    },
    /// Try the next instruction, and `other` if that fails.
    Split {
        other: usize,
    },
    Jump(usize),
    Save(usize),
    /// Forget the captures of the groups from the first up to the second.
    Clear(usize, usize),
    Start,
    End,
    Boundary(bool),
    BackRef {
        group: usize,
        back: bool,
    },
    /// A repeat of a single character, which needs far less remembering.
    Run {
        single: Single,
        min: u32,
        max: u32,
        greedy: bool,
        back: bool,
    },
    RepeatStart(usize),
    /// Before each round: whether to go into the body that follows.
    Repeat {
        register: usize,
        min: u32,
        max: u32,
        greedy: bool,
        exit: usize,
    },
    /// After a round, back to its `Repeat`.
    RepeatEnd {
        register: usize,
        min: u32,
        head: usize,
    },
    /// What follows, up to its `LookEnd`, is matched and then left behind.
    Look {
        negated: bool,
        next: usize,
    },
    LookEnd,
    Match,
}

pub(super) struct Program {
    pub code: Vec<Inst>,
    pub classes: Vec<Class>,
    /// How many repeats keep count.
    pub registers: usize,
}

struct Compiler<'a> {
    names: &'a [Option<String>],
    program: Program,
}

pub(super) fn compile(pattern: &Pattern) -> Result<Program, String> {
    let mut compiler = Compiler {
        names: &pattern.names,
        program: Program {
            code: vec![Inst::Save(0)],
            classes: Vec::new(),
            registers: 0,
        },
    };
    compiler.node(&pattern.node, false)?;
    compiler.push(Inst::Save(1));
    compiler.push(Inst::Match);
    Ok(compiler.program)
}

impl Compiler<'_> {
    fn push(&mut self, inst: Inst) -> usize {
        self.program.code.push(inst);
        self.program.code.len() - 1
    }

    fn here(&self) -> usize {
        self.program.code.len()
    }

    fn single(&mut self, node: &Node) -> Option<Single> {
        Some(match node {
            Node::Char(c) => Single::Char(*c),
            Node::Any => Single::Any,
            Node::Class(class) => {
                self.program.classes.push(class.clone());
                Single::Class(self.program.classes.len() - 1)
            }
            _ => return None,
        })
    }

    fn node(&mut self, node: &Node, back: bool) -> Result<(), String> {
        if let Some(single) = self.single(node) {
            self.push(Inst::One { single, back });
            return Ok(());
        }
        match node {
            Node::Char(_) | Node::Any | Node::Class(_) => {}
            Node::Concat(terms) => {
                if back {
                    for term in terms.iter().rev() {
                        self.node(term, back)?;
                    }
                } else {
                    for term in terms {
                        self.node(term, back)?;
                    }
                }
            }
            Node::Alternatives(alternatives) => {
                let mut ends = Vec::new();
                for (at, alternative) in alternatives.iter().enumerate() {
                    if at + 1 == alternatives.len() {
                        self.node(alternative, back)?;
                        break;
                    }
                    let split = self.push(Inst::Split { other: 0 });
                    self.node(alternative, back)?;
                    ends.push(self.push(Inst::Jump(0)));
                    let other = self.here();
                    self.program.code[split] = Inst::Split { other };
                }
                let end = self.here();
                for at in ends {
                    self.program.code[at] = Inst::Jump(end);
                }
            }
            Node::Capture(number, node) => {
                let (first, last) = (2 * number, 2 * number + 1);
                // Running backwards, the end of the group is reached first.
                let (first, last) = if back { (last, first) } else { (first, last) };
                self.push(Inst::Save(first));
                self.node(node, back)?;
                self.push(Inst::Save(last));
            }
            Node::Start => {
                self.push(Inst::Start);
            }
            Node::End => {
                self.push(Inst::End);
            }
            Node::Boundary(negated) => {
                self.push(Inst::Boundary(*negated));
            }
            Node::BackRef(group) => {
                self.push(Inst::BackRef {
                    group: *group,
                    back,
                });
            }
            Node::NamedRef(name) => {
                let at = self.names.iter().position(|n| n.as_deref() == Some(name));
                let group = at.ok_or("no group has that name")? + 1;
                self.push(Inst::BackRef { group, back });
            }
            Node::Look {
                behind,
                negated,
                node,
            } => {
                let look = self.push(Inst::Jump(0));
                self.node(node, *behind)?;
                self.push(Inst::LookEnd);
                self.program.code[look] = Inst::Look {
                    negated: *negated,
                    next: self.here(),
                };
            }
            Node::Repeat {
                node,
                min,
                max,
                greedy,
                groups,
            } => {
                let (min, max, greedy) = (*min, *max, *greedy);
                if let Some(single) = self.single(node) {
                    self.push(Inst::Run {
                        single,
                        min,
                        max,
                        greedy,
                        back,
                    });
                    return Ok(());
                }
                if max == 0 {
                    return Ok(());
                }
                let register = self.program.registers;
                self.program.registers += 1;
                self.push(Inst::RepeatStart(register));
                let head = self.push(Inst::Jump(0));
                if groups.0 < groups.1 {
                    self.push(Inst::Clear(groups.0, groups.1));
                }
                self.node(node, back)?;
                self.push(Inst::RepeatEnd {
                    register,
                    min,
                    head,
                });
                self.program.code[head] = Inst::Repeat {
                    register,
                    min,
                    max,
                    greedy,
                    exit: self.here(),
                };
            }
        }
        Ok(())
    }
}
