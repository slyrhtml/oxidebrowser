//! Does a selector match an element?

use oxide_css::{AttributeMatch, Combinator, Compound, PseudoClass, Selector};
use oxide_dom::{Document, Element, NodeData, NodeId};

pub fn matches(doc: &Document, node: NodeId, selector: &Selector) -> bool {
    compound(doc, node, &selector.subject)
        && context(doc, node, &selector.context) == Outcome::Matched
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

fn context(doc: &Document, node: NodeId, rest: &[(Combinator, Compound)]) -> Outcome {
    let Some(((combinator, wanted), rest)) = rest.split_first() else {
        return Outcome::Matched;
    };
    let is_element = |n: &NodeId| doc.element(*n).is_some();
    let try_at = |candidate: NodeId| {
        if compound(doc, candidate, wanted) {
            context(doc, candidate, rest)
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

fn compound(doc: &Document, node: NodeId, wanted: &Compound) -> bool {
    let Some(element) = doc.element(node) else {
        return false;
    };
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
        && wanted.pseudos.iter().all(|p| pseudo(doc, node, p))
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

fn pseudo(doc: &Document, node: NodeId, wanted: &PseudoClass) -> bool {
    let siblings = || doc.parent(node).map_or(&[][..], |p| doc.children(p));
    match wanted {
        PseudoClass::Root => doc.parent(node) == Some(doc.root()),
        PseudoClass::Link => doc
            .element(node)
            .is_some_and(|e| matches!(e.name.as_str(), "a" | "area") && e.attr("href").is_some()),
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
            let counts = |&s: &NodeId| doc.element(s).is_some() && (!of_type || doc.tag(s) == tag);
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
        PseudoClass::Not(list) => !list.iter().any(|c| compound(doc, node, c)),
        PseudoClass::Any(list) => list.iter().any(|c| compound(doc, node, c)),
        PseudoClass::Never | PseudoClass::Element(_) => false,
    }
}
