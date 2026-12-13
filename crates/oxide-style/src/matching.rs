//! Does a selector match an element?

use std::{
    cell::{OnceCell, RefCell},
    collections::HashMap,
};

use oxide_css::{AttributeMatch, Combinator, Compound, PseudoClass, Relative, Selector};
use oxide_dom::{Document, Element, NodeData, NodeId};

/// Matches selectors against one document, which must not change meanwhile.
pub struct Matcher<'a> {
    pub doc: &'a Document,
    /// The elements of the tree, in document order.
    elements: OnceCell<Vec<NodeId>>,
    /// For each `:has()` asked about, a bit for each node it holds for. The
    /// key is where its arguments are, which stay put as long as the sheets.
    has: RefCell<HashMap<*const Relative, Vec<u64>>>,
}

#[derive(PartialEq)]
enum Outcome {
    Matched,
    /// This candidate failed; a different one may still work.
    Failed,
    /// Ran out of ancestors: no candidate further out can work either. Without
    /// this, chains of descendant combinators backtrack exponentially.
    FailedOutright,
}

/// Whether one selector matches one element. Styling a whole document goes
/// through a [`Matcher`], which remembers what `:has()` has found out.
pub fn matches(doc: &Document, node: NodeId, selector: &Selector) -> bool {
    Matcher::new(doc).matches(node, selector)
}

impl<'a> Matcher<'a> {
    pub fn new(doc: &'a Document) -> Self {
        Self {
            doc,
            elements: OnceCell::new(),
            has: RefCell::default(),
        }
    }

    pub fn matches(&self, node: NodeId, selector: &Selector) -> bool {
        self.compound(node, &selector.subject)
            && self.context(node, &selector.context) == Outcome::Matched
    }

    fn context(&self, node: NodeId, rest: &[(Combinator, Compound)]) -> Outcome {
        let Some(((combinator, wanted), rest)) = rest.split_first() else {
            return Outcome::Matched;
        };
        let doc = self.doc;
        let is_element = |n: &NodeId| doc.element(*n).is_some();
        let try_at = |candidate: NodeId| {
            if self.compound(candidate, wanted) {
                self.context(candidate, rest)
            } else {
                Outcome::Failed
            }
        };
        match combinator {
            Combinator::Child => match doc.parent(node).filter(is_element) {
                Some(parent) => try_at(parent),
                None => Outcome::Failed,
            },
            Combinator::Descendant => {
                for ancestor in doc.ancestors(node).filter(is_element) {
                    match try_at(ancestor) {
                        Outcome::Failed => {}
                        decided => return decided,
                    }
                }
                Outcome::FailedOutright
            }
            Combinator::NextSibling => match earlier_siblings(doc, node).next() {
                Some(sibling) => try_at(sibling),
                None => Outcome::Failed,
            },
            Combinator::LaterSibling => {
                for sibling in earlier_siblings(doc, node) {
                    match try_at(sibling) {
                        Outcome::Failed => {}
                        decided => return decided,
                    }
                }
                Outcome::Failed
            }
        }
    }

    fn compound(&self, node: NodeId, wanted: &Compound) -> bool {
        let Some(element) = self.doc.element(node) else {
            return false;
        };
        let has = |p: &&PseudoClass| matches!(p, PseudoClass::Has(_));
        wanted.tag.as_ref().is_none_or(|t| *t == element.name)
            && wanted.ids.iter().all(|id| element.id() == Some(id))
            && wanted
                .classes
                .iter()
                .all(|c| element.classes().any(|have| have == c))
            && wanted
                .attributes
                .iter()
                .all(|a| attribute(element, &a.name, &a.matcher))
            // `:has()` costs the most to find out, so it is asked last.
            && wanted.pseudos.iter().filter(|p| !has(p)).all(|p| self.pseudo(node, p))
            && wanted.pseudos.iter().filter(has).all(|p| self.pseudo(node, p))
    }

    fn pseudo(&self, node: NodeId, wanted: &PseudoClass) -> bool {
        let doc = self.doc;
        let siblings = || doc.parent(node).map_or(&[][..], |p| doc.children(p));
        match wanted {
            PseudoClass::Root => doc.parent(node) == Some(doc.root()),
            PseudoClass::Link => doc.element(node).is_some_and(|e| {
                matches!(e.name.as_str(), "a" | "area") && e.attr("href").is_some()
            }),
            PseudoClass::Empty => doc.children(node).iter().all(|&c| match doc.data(c) {
                NodeData::Element(_) => false,
                NodeData::Text(t) => t.is_empty(),
                _ => true,
            }),
            PseudoClass::Nth {
                a,
                b,
                from_end,
                of_type,
            } => {
                let tag = doc.tag(node);
                let counts =
                    |&s: &NodeId| doc.element(s).is_some() && (!of_type || doc.tag(s) == tag);
                let all = siblings();
                let Some(at) = all.iter().position(|&s| s == node) else {
                    return false;
                };
                let before = if *from_end {
                    all[at + 1..].iter().filter(|s| counts(s)).count()
                } else {
                    all[..at].iter().filter(|s| counts(s)).count()
                };
                let position = before as i64 + 1;
                let (a, b) = (i64::from(*a), i64::from(*b));
                let offset = position - b;
                if a == 0 {
                    offset == 0
                } else {
                    offset % a == 0 && offset / a >= 0
                }
            }
            PseudoClass::OnlyChild => {
                siblings()
                    .iter()
                    .filter(|&&s| doc.element(s).is_some())
                    .count()
                    == 1
            }
            PseudoClass::Not(list) => !list.iter().any(|s| self.matches(node, s)),
            PseudoClass::Any(list) => list.iter().any(|s| self.matches(node, s)),
            PseudoClass::Has(list) => self.has(node, list),
            PseudoClass::Never | PseudoClass::Element(_) => false,
        }
    }

    fn has(&self, node: NodeId, wanted: &[Relative]) -> bool {
        let (word, bit) = (node.index() / 64, 1 << (node.index() % 64));
        if let Some(found) = self.has.borrow().get(&wanted.as_ptr()) {
            return found[word] & bit != 0;
        }
        let found = self.holders(wanted);
        let holds = found[word] & bit != 0;
        self.has.borrow_mut().insert(wanted.as_ptr(), found);
        holds
    }

    /// Which elements `:has(wanted)` holds for. It works outwards from what
    /// the selectors name, over the whole document at once, so the cost stays
    /// in proportion to the document however deep or wide it is.
    fn holders(&self, wanted: &[Relative]) -> Vec<u64> {
        let elements = self
            .elements
            .get_or_init(|| self.doc.descendants(self.doc.root()).collect());
        let mut out = vec![0; self.doc.len().div_ceil(64)];
        for Relative {
            combinator,
            selector,
        } in wanted
        {
            let mut found = vec![false; self.doc.len()];
            for &node in elements {
                found[node.index()] = self.compound(node, &selector.subject);
            }
            for (combinator, compound) in &selector.context {
                found = self.step(elements, &found, *combinator);
                for &node in elements {
                    let at = node.index();
                    found[at] = found[at] && self.compound(node, compound);
                }
            }
            for (i, holds) in self.step(elements, &found, *combinator).iter().enumerate() {
                out[i / 64] |= u64::from(*holds) << (i % 64);
            }
        }
        out
    }

    /// The elements from which `combinator` leads to one of those `found`.
    fn step(&self, elements: &[NodeId], found: &[bool], combinator: Combinator) -> Vec<bool> {
        let doc = self.doc;
        let mut out = vec![false; found.len()];
        match combinator {
            Combinator::Child | Combinator::Descendant => {
                // Backwards, so an element's descendants are done before it.
                for &node in elements.iter().rev() {
                    let further = combinator == Combinator::Descendant && out[node.index()];
                    if (found[node.index()] || further)
                        && let Some(parent) = doc.parent(node)
                    {
                        out[parent.index()] = doc.element(parent).is_some();
                    }
                }
            }
            Combinator::NextSibling | Combinator::LaterSibling => {
                for &parent in std::iter::once(&doc.root()).chain(elements) {
                    let (mut next, mut later) = (false, false);
                    for &child in doc.children(parent).iter().rev() {
                        if doc.element(child).is_none() {
                            continue;
                        }
                        out[child.index()] = if combinator == Combinator::NextSibling {
                            next
                        } else {
                            later
                        };
                        next = found[child.index()];
                        later |= next;
                    }
                }
            }
        }
        out
    }
}

/// Element siblings before `node`, nearest first.
fn earlier_siblings(doc: &Document, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    let siblings = doc.parent(node).map_or(&[][..], |p| doc.children(p));
    let at = siblings.iter().position(|&s| s == node).unwrap_or(0);
    siblings[..at]
        .iter()
        .rev()
        .copied()
        .filter(|&s| doc.element(s).is_some())
}

fn attribute(element: &Element, name: &str, matcher: &AttributeMatch) -> bool {
    let Some(value) = element.attr(name) else {
        return false;
    };
    match matcher {
        AttributeMatch::Exists => true,
        AttributeMatch::Equals(v) => value == v,
        AttributeMatch::Prefix(v) => !v.is_empty() && value.starts_with(v.as_str()),
        AttributeMatch::Suffix(v) => !v.is_empty() && value.ends_with(v.as_str()),
        AttributeMatch::Substring(v) => !v.is_empty() && value.contains(v.as_str()),
        AttributeMatch::Word(v) => value.split_ascii_whitespace().any(|w| w == v),
        AttributeMatch::Dash(v) => value
            .strip_prefix(v.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-')),
    }
}
