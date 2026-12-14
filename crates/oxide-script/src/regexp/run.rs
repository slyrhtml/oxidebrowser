//! The matcher. It backtracks with a stack of its own, so that no pattern can
//! exhaust the program's, and it gives up when it has done too much.

use super::{
    Flags, Stopped,
    compile::{Inst, Program, Single},
    parse::{ClassItem, Set},
};
use crate::ops::is_space;

/// Most places it will keep to come back to.
const MAX_STACK: usize = 1_000_000;

/// A capture that has not been made.
pub(crate) const UNSET: usize = usize::MAX;

pub(super) enum Frame {
    /// Go on from here if what came after fails.
    Try {
        pc: usize,
        at: usize,
    },
    Capture {
        slot: usize,
        old: usize,
    },
    Register {
        register: usize,
        old: (u32, usize),
    },
    /// A greedy run that can give back one more character.
    Shrink {
        pc: usize,
        at: usize,
        least: usize,
        back: bool,
    },
    /// A lazy run that can take one more.
    Grow {
        pc: usize,
        at: usize,
        count: u32,
    },
    /// A lazy repeat that can do one more round.
    Again {
        pc: usize,
        at: usize,
        register: usize,
    },
    /// Where a lookaround began.
    Look {
        negated: bool,
        at: usize,
        next: usize,
    },
}

pub(super) struct Matcher<'a> {
    pub program: &'a Program,
    pub flags: Flags,
    pub input: &'a [u16],
    /// Work left.
    pub budget: u64,
    pub state: State,
}

/// The matcher's lists, kept from one starting place to the next.
#[derive(Default)]
pub(super) struct State {
    registers: Vec<(u32, usize)>,
    stack: Vec<Frame>,
    /// Where in the stack each open lookaround's frame is.
    looks: Vec<usize>,
}

fn is_line_end(c: u32) -> bool {
    matches!(c, 0x0A | 0x0D | 0x2028 | 0x2029)
}

/// The other case of a character, where that is one character.
fn single(mut mapped: impl Iterator<Item = char>) -> Option<u32> {
    let first = mapped.next()?;
    mapped.next().is_none().then(|| u32::from(first))
}

fn upper(c: u32) -> u32 {
    char::from_u32(c)
        .and_then(|c| single(c.to_uppercase()))
        .unwrap_or(c)
}

fn lower(c: u32) -> u32 {
    char::from_u32(c)
        .and_then(|c| single(c.to_lowercase()))
        .unwrap_or(c)
}

/// What two characters must share to match when case is ignored.
fn canonical(c: u32, unicode: bool) -> u32 {
    let up = upper(c);
    if unicode {
        // Close to Unicode's simple case folding.
        lower(up)
    } else if up > 0xFFFF || c >= 128 && up < 128 {
        c
    } else {
        up
    }
}

fn in_set(set: Set, c: u32) -> bool {
    let c = char::from_u32(c);
    match set {
        Set::Digit => c.is_some_and(|c| c.is_ascii_digit()),
        Set::Word => c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_'),
        Set::Space => c.is_some_and(is_space),
    }
}

impl Matcher<'_> {
    /// The character at `at`, or before it going backwards, and where that
    /// leaves off.
    fn read(&self, at: usize, back: bool) -> Option<(u32, usize)> {
        let unit = |i: usize| self.input.get(i).map(|&u| u32::from(u));
        let pair =
            |high: u32, low: u32| 0x10000 + ((high - 0xD800) << 10) + (low.wrapping_sub(0xDC00));
        if back {
            let before = at.checked_sub(1)?;
            let c = unit(before)?;
            if self.flags.unicode
                && (0xDC00..=0xDFFF).contains(&c)
                && let Some(high @ 0xD800..=0xDBFF) = before.checked_sub(1).and_then(unit)
            {
                return Some((pair(high, c), before - 1));
            }
            Some((c, before))
        } else {
            let c = unit(at)?;
            if self.flags.unicode
                && (0xD800..=0xDBFF).contains(&c)
                && let Some(low @ 0xDC00..=0xDFFF) = unit(at + 1)
            {
                return Some((pair(c, low), at + 2));
            }
            Some((c, at + 1))
        }
    }

    fn class_holds(&self, items: &[ClassItem], c: u32) -> bool {
        items.iter().any(|item| match *item {
            ClassItem::Range(from, to) => (from..=to).contains(&c),
            ClassItem::Set(set, negated) => in_set(set, c) != negated,
        })
    }

    fn matches(&self, single: Single, c: u32) -> bool {
        let fold = self.flags.ignore_case;
        let unicode = self.flags.unicode;
        match single {
            Single::Char(wanted) => {
                c == wanted || fold && canonical(c, unicode) == canonical(wanted, unicode)
            }
            Single::Any => self.flags.dot_all || !is_line_end(c),
            Single::Class(at) => {
                let class = &self.program.classes[at];
                let held = if fold {
                    let wanted = canonical(c, unicode);
                    let cases = [c, lower(c), upper(c), lower(upper(c)), upper(lower(c))];
                    cases.into_iter().any(|other| {
                        canonical(other, unicode) == wanted && self.class_holds(&class.items, other)
                    })
                } else {
                    self.class_holds(&class.items, c)
                };
                held != class.negated
            }
        }
    }

    /// Consumes one character if it fits.
    fn one(&self, single: Single, at: usize, back: bool) -> Option<usize> {
        let (c, next) = self.read(at, back)?;
        self.matches(single, c).then_some(next)
    }

    fn word_at(&self, at: Option<usize>) -> bool {
        at.and_then(|at| self.input.get(at)).is_some_and(|&u| {
            let u = u32::from(u);
            // With `u` and `i`, the long s and the Kelvin sign fold into words.
            in_set(Set::Word, u)
                || self.flags.unicode && self.flags.ignore_case && matches!(u, 0x17F | 0x212A)
        })
    }

    fn spend(&mut self, work: u64) -> Result<(), Stopped> {
        self.budget = self.budget.checked_sub(work).ok_or(Stopped::Steps)?;
        Ok(())
    }

    /// Where the repeated group matched again, ending at the new position.
    fn again(&self, group: (usize, usize), at: usize, back: bool) -> Option<usize> {
        let length = group.1.checked_sub(group.0)?;
        let start = if back { at.checked_sub(length)? } else { at };
        let there = self.input.get(start..start + length)?;
        let wanted = self.input.get(group.0..group.1)?;
        let same = there == wanted
            || self.flags.ignore_case
                && there.iter().zip(wanted).all(|(&a, &b)| {
                    let unicode = self.flags.unicode;
                    canonical(a.into(), unicode) == canonical(b.into(), unicode)
                });
        same.then_some(if back { start } else { start + length })
    }

    /// Matches starting exactly at `from`. The captures are two places each,
    /// the whole match first.
    pub fn at(&mut self, from: usize, captures: &mut [usize]) -> Result<bool, Stopped> {
        let mut state = std::mem::take(&mut self.state);
        state.registers.clear();
        state.registers.resize(self.program.registers, (0, UNSET));
        state.stack.clear();
        state.looks.clear();
        let found = self.follow(from, captures, &mut state);
        self.state = state;
        found
    }

    fn follow(
        &mut self,
        from: usize,
        captures: &mut [usize],
        state: &mut State,
    ) -> Result<bool, Stopped> {
        captures.fill(UNSET);
        let code = &self.program.code;
        let State {
            registers,
            stack,
            looks,
        } = state;
        let (mut pc, mut at) = (0, from);
        loop {
            self.spend(1)?;
            if stack.len() > MAX_STACK {
                return Err(Stopped::Backtracking);
            }
            let mut failed = false;
            match code[pc] {
                Inst::One { single, back } => match self.one(single, at, back) {
                    Some(next) => (at, pc) = (next, pc + 1),
                    None => failed = true,
                },
                Inst::Split { other } => {
                    stack.push(Frame::Try { pc: other, at });
                    pc += 1;
                }
                Inst::Jump(to) => pc = to,
                Inst::Save(slot) => {
                    let old = captures[slot];
                    stack.push(Frame::Capture { slot, old });
                    captures[slot] = at;
                    pc += 1;
                }
                Inst::Clear(first, end) => {
                    let slots = captures.iter_mut().enumerate();
                    for (slot, held) in slots.take(2 * end).skip(2 * first) {
                        if *held != UNSET {
                            stack.push(Frame::Capture { slot, old: *held });
                            *held = UNSET;
                        }
                    }
                    pc += 1;
                }
                Inst::Start => {
                    failed = !(at == 0
                        || self.flags.multiline && is_line_end(self.input[at - 1].into()));
                    pc += 1;
                }
                Inst::End => {
                    failed = !(at == self.input.len()
                        || self.flags.multiline && is_line_end(self.input[at].into()));
                    pc += 1;
                }
                Inst::Boundary(negated) => {
                    let edge = self.word_at(at.checked_sub(1)) != self.word_at(Some(at));
                    failed = edge == negated;
                    pc += 1;
                }
                Inst::BackRef { group, back } => {
                    let made = (captures[2 * group], captures[2 * group + 1]);
                    pc += 1;
                    // A group that has not matched repeats as nothing.
                    if made.0 != UNSET && made.1 != UNSET {
                        self.spend((made.1.saturating_sub(made.0) / 16) as u64)?;
                        match self.again(made, at, back) {
                            Some(next) => at = next,
                            None => failed = true,
                        }
                    }
                }
                Inst::Run {
                    single,
                    min,
                    max,
                    greedy,
                    back,
                } => {
                    let mut count = 0;
                    while count < min {
                        self.spend(1)?;
                        let Some(next) = self.one(single, at, back) else {
                            failed = true;
                            break;
                        };
                        (at, count) = (next, count + 1);
                    }
                    if !failed && greedy {
                        let least = at;
                        while count < max {
                            self.spend(1)?;
                            let Some(next) = self.one(single, at, back) else {
                                break;
                            };
                            (at, count) = (next, count + 1);
                        }
                        if at != least {
                            stack.push(Frame::Shrink {
                                pc: pc + 1,
                                at,
                                least,
                                back,
                            });
                        }
                    } else if !failed && count < max {
                        stack.push(Frame::Grow { pc, at, count });
                    }
                    pc += 1;
                }
                Inst::RepeatStart(register) => {
                    let old = registers[register];
                    stack.push(Frame::Register { register, old });
                    registers[register] = (0, UNSET);
                    pc += 1;
                }
                Inst::Repeat {
                    register,
                    min,
                    max,
                    greedy,
                    exit,
                } => {
                    let old = registers[register];
                    let count = old.0;
                    if count >= max {
                        pc = exit;
                    } else if count >= min && !greedy {
                        stack.push(Frame::Again { pc, at, register });
                        pc = exit;
                    } else {
                        if count >= min {
                            stack.push(Frame::Try { pc: exit, at });
                        }
                        stack.push(Frame::Register { register, old });
                        registers[register] = (count + 1, at);
                        pc += 1;
                    }
                }
                Inst::RepeatEnd {
                    register,
                    min,
                    head,
                } => {
                    let (count, began) = registers[register];
                    // A round beyond those required must get somewhere.
                    failed = at == began && count > min;
                    pc = head;
                }
                Inst::Look { negated, next } => {
                    looks.push(stack.len());
                    stack.push(Frame::Look { negated, at, next });
                    pc += 1;
                }
                Inst::LookEnd => {
                    let Some(mark) = looks.pop() else {
                        return Ok(false);
                    };
                    let inside = stack.split_off(mark);
                    self.spend(inside.len() as u64)?;
                    let Some(&Frame::Look {
                        negated,
                        at: began,
                        next,
                    }) = inside.first()
                    else {
                        return Ok(false);
                    };
                    if negated {
                        // It matched, so undo what it did and fail.
                        for frame in inside.into_iter().rev() {
                            match frame {
                                Frame::Capture { slot, old } => captures[slot] = old,
                                Frame::Register { register, old } => registers[register] = old,
                                _ => {}
                            }
                        }
                        failed = true;
                    } else {
                        // Its choices are settled, but what it captured is
                        // still undone if something later fails.
                        stack.extend(inside.into_iter().filter(|frame| {
                            matches!(frame, Frame::Capture { .. } | Frame::Register { .. })
                        }));
                        (at, pc) = (began, next);
                    }
                }
                Inst::Match => return Ok(true),
            }
            while failed {
                self.spend(1)?;
                let Some(frame) = stack.pop() else {
                    return Ok(false);
                };
                match frame {
                    Frame::Try { pc: to, at: from } => (pc, at, failed) = (to, from, false),
                    Frame::Capture { slot, old } => captures[slot] = old,
                    Frame::Register { register, old } => registers[register] = old,
                    Frame::Shrink {
                        pc: to,
                        at: end,
                        least,
                        back,
                    } => {
                        // One character nearer to where the run began.
                        let Some((_, less)) = self.read(end, !back) else {
                            continue;
                        };
                        if less != least {
                            stack.push(Frame::Shrink {
                                pc: to,
                                at: less,
                                least,
                                back,
                            });
                        }
                        (pc, at, failed) = (to, less, false);
                    }
                    Frame::Grow {
                        pc: run,
                        at: end,
                        count,
                    } => {
                        let Inst::Run {
                            single, max, back, ..
                        } = code[run]
                        else {
                            continue;
                        };
                        let Some(more) = self.one(single, end, back) else {
                            continue;
                        };
                        if count + 1 < max {
                            stack.push(Frame::Grow {
                                pc: run,
                                at: more,
                                count: count + 1,
                            });
                        }
                        (pc, at, failed) = (run + 1, more, false);
                    }
                    Frame::Again {
                        pc: head,
                        at: from,
                        register,
                    } => {
                        let old = registers[register];
                        stack.push(Frame::Register { register, old });
                        registers[register] = (old.0 + 1, from);
                        (pc, at, failed) = (head + 1, from, false);
                    }
                    Frame::Look {
                        negated,
                        at: began,
                        next,
                    } => {
                        looks.pop();
                        // Not matching is what a negated one wants.
                        if negated {
                            (pc, at, failed) = (next, began, false);
                        }
                    }
                }
            }
        }
    }
}
