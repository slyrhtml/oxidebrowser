//! The operations the prelude builds the DOM from. Every argument comes from a
//! script, so each is checked.

use std::time::Instant;

use oxide_css::{Selector, tokenize};
use oxide_dom::{
    Document, NodeData, NodeId,
    forms::{ControlKind, FormState, control_kind, option_value, options},
};
use oxide_network::Url;
use oxide_script::{Host, HostValue};
use oxide_style::Matcher;

/// How deep a script may make the tree. Layout walks it by recursion.
const MAX_DEPTH: usize = oxide_html::MAX_DEPTH + 2;
/// How many nodes a script may add to a page.
pub(super) const MAX_MADE: usize = 100_000;
/// How many messages of one run are kept.
const MAX_ALERTS: usize = 3;

pub(super) struct DomHost {
    /// The page's document and forms, while a script is running.
    pub document: Document,
    pub forms: FormState,
    pub url: Url,
    pub viewport: [f32; 2],
    pub started: Instant,
    /// When the next timer is due, in milliseconds since `started`.
    pub wake: Option<f64>,
    pub alerts: Vec<String>,
    pub forms_changed: bool,
    /// The most nodes the document may come to hold.
    pub node_limit: usize,
    /// Work done that one step does not cover.
    cost: u64,
}

type Answer = Result<HostValue, String>;

fn text(value: impl Into<String>) -> HostValue {
    HostValue::String(value.into())
}

fn handle(node: NodeId) -> HostValue {
    HostValue::Number(node.index() as f64)
}

fn optional(node: Option<NodeId>) -> HostValue {
    node.map_or(HostValue::Null, handle)
}

fn handles(nodes: impl IntoIterator<Item = NodeId>) -> HostValue {
    HostValue::List(nodes.into_iter().map(handle).collect())
}

/// A name that can stand in markup.
fn name(value: &str) -> Result<String, String> {
    let bad = |c: char| c.is_whitespace() || c.is_control() || "\"'<>/=".contains(c);
    if value.is_empty() || value.len() > 256 || value.contains(bad) {
        return Err(format!("`{value}` is not a name"));
    }
    Ok(value.to_ascii_lowercase())
}

impl DomHost {
    pub fn new(url: Url) -> DomHost {
        DomHost {
            document: Document::new(),
            forms: FormState::default(),
            url,
            viewport: [1280.0, 720.0],
            started: Instant::now(),
            wake: None,
            alerts: Vec::new(),
            forms_changed: false,
            node_limit: MAX_MADE,
            cost: 0,
        }
    }

    pub fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    fn spend(&mut self, nodes: usize) {
        self.cost += nodes as u64;
    }

    fn room_for(&self, nodes: usize) -> Result<(), String> {
        if self.document.len().saturating_add(nodes) > self.node_limit {
            return Err("the page has too many nodes".to_owned());
        }
        Ok(())
    }

    /// Puts `child` in `parent`, unless that would make the tree too deep.
    fn insert(
        &mut self,
        parent: NodeId,
        child: NodeId,
        before: Option<NodeId>,
    ) -> Result<(), String> {
        let depth = self.document.ancestors(parent).count();
        let height = self.document.height(child);
        self.spend(height);
        if depth + 1 + height > MAX_DEPTH {
            return Err("the tree would be too deep".to_owned());
        }
        match before {
            Some(before) => self.document.insert_before(parent, child, before),
            None => self.document.append_child(parent, child),
        }
        .map_err(|error| error.to_string())
    }

    fn child_named(&self, parent: NodeId, tag: &str) -> Option<NodeId> {
        let children = self.document.children(parent).iter();
        children
            .copied()
            .find(|&n| self.document.tag(n) == Some(tag))
    }

    fn set_text(&mut self, node: NodeId, value: &str) -> Result<(), String> {
        if self.document.set_text(node, value) {
            return Ok(());
        }
        // Keeping the one text node there is spares making another each time.
        if let &[only] = self.document.children(node)
            && !value.is_empty()
            && matches!(self.document.data(only), NodeData::Text(_))
        {
            self.document.set_text(only, value);
            return Ok(());
        }
        self.spend(self.document.children(node).len());
        self.document.clear(node);
        if !value.is_empty() {
            self.room_for(1)?;
            let made = self.document.create_text(value);
            self.insert(node, made, None)?;
        }
        Ok(())
    }

    fn set_markup(&mut self, node: NodeId, markup: &str) -> Result<(), String> {
        if self.document.element(node).is_none() {
            return Err("only an element has markup".to_owned());
        }
        self.spend(markup.len() / 16);
        let fragment = oxide_html::parse_fragment(markup);
        self.room_for(fragment.len())?;
        self.spend(fragment.len() + self.document.children(node).len());
        self.document.clear(node);
        let body = fragment.elements_by_tag("body").next();
        for &child in body.map_or(&[][..], |body| fragment.children(body)) {
            let copy = self.document.import(&fragment, child, true);
            self.insert(node, copy, None)?;
        }
        self.listen_in(node);
        Ok(())
    }

    /// Marks the elements in `node` that have an `onclick` attribute.
    pub fn listen_in(&mut self, node: NodeId) {
        let found: Vec<NodeId> = std::iter::once(node)
            .chain(self.document.descendants(node))
            .filter(|&n| {
                self.document
                    .element(n)
                    .is_some_and(|e| e.attr("onclick").is_some())
            })
            .collect();
        for node in found {
            self.document.listen(node);
        }
    }

    fn query(&mut self, scope: NodeId, selector: &str, first: bool) -> Answer {
        let selectors = self.selectors(selector)?;
        let matcher = Matcher::new(&self.document);
        let mut found = Vec::new();
        let mut looked = 0;
        for node in self.document.descendants(scope) {
            looked += 1;
            if selectors.iter().any(|s| matcher.matches(node, s)) {
                found.push(node);
                if first {
                    break;
                }
            }
        }
        self.spend(looked * selectors.len());
        Ok(match first {
            true => optional(found.first().copied()),
            false => handles(found),
        })
    }

    fn selectors(&mut self, written: &str) -> Result<Vec<Selector>, String> {
        self.spend(written.len());
        if written.len() > 4096 {
            return Err("the selector is too long".to_owned());
        }
        let mut selectors = Selector::parse_list(&tokenize(written))
            .ok_or_else(|| format!("`{written}` is not a selector Oxide can read"))?;
        // A pseudo-element is not something a script can be handed.
        selectors.retain(|s| s.pseudo_element.is_none());
        Ok(selectors)
    }

    fn value(&mut self, node: NodeId) -> Answer {
        let doc = &self.document;
        Ok(match control_kind(doc, node) {
            Some(ControlKind::Select) => text(
                self.forms
                    .selected(doc, node)
                    .map(|o| option_value(doc, o))
                    .unwrap_or_default(),
            ),
            Some(ControlKind::Checkbox | ControlKind::Radio) => {
                let written = doc.element(node).and_then(|e| e.attr("value"));
                text(written.unwrap_or("on"))
            }
            Some(_) => text(self.forms.value(doc, node)),
            None if doc.tag(node) == Some("option") => text(option_value(doc, node)),
            None => text(
                doc.element(node)
                    .and_then(|e| e.attr("value"))
                    .unwrap_or(""),
            ),
        })
    }

    fn set_value(&mut self, node: NodeId, value: &str) {
        let doc = &self.document;
        match control_kind(doc, node) {
            Some(ControlKind::Select) => {
                let wanted = options(doc, node).find(|&o| option_value(doc, o) == value);
                if let Some(option) = wanted {
                    self.forms.select(doc, node, option);
                }
            }
            Some(kind) if kind.is_text() || kind == ControlKind::Hidden => {
                self.forms.set_value(node, value);
            }
            _ => {
                self.document.set_attribute(node, "value", value);
                return;
            }
        }
        self.forms_changed = true;
    }

    fn location(&self) -> HostValue {
        let url = &self.url;
        let with = |mark: char, part: Option<&str>| match part {
            Some(part) if !part.is_empty() => format!("{mark}{part}"),
            _ => String::new(),
        };
        let port = url.port().map(|p| p.to_string()).unwrap_or_default();
        let hostname = url.host_str().unwrap_or_default();
        let host = if port.is_empty() {
            hostname.to_owned()
        } else {
            format!("{hostname}:{port}")
        };
        let parts = [
            url.to_string(),
            format!("{}:", url.scheme()),
            host,
            hostname.to_owned(),
            port,
            url.path().to_owned(),
            with('?', url.query()),
            with('#', url.fragment()),
            url.origin().ascii_serialization(),
        ];
        HostValue::List(parts.into_iter().map(HostValue::String).collect())
    }
}

/// The arguments of one call.
struct Given<'a>(&'a [HostValue]);

impl<'a> Given<'a> {
    fn text(&self, at: usize) -> Result<&'a str, String> {
        match self.0.get(at) {
            Some(HostValue::String(value)) => Ok(value),
            _ => Err("expected a string".to_owned()),
        }
    }

    fn flag(&self, at: usize) -> bool {
        matches!(self.0.get(at), Some(HostValue::Boolean(true)))
    }

    fn number(&self, at: usize) -> Option<f64> {
        match self.0.get(at) {
            Some(HostValue::Number(value)) if value.is_finite() => Some(*value),
            _ => None,
        }
    }

    fn node(&self, document: &Document, at: usize) -> Result<NodeId, String> {
        self.number(at)
            .filter(|n| *n >= 0.0 && n.fract() == 0.0)
            .and_then(|n| document.node(n as usize))
            .ok_or_else(|| "expected a node".to_owned())
    }
}

impl Host for DomHost {
    fn take_cost(&mut self) -> u64 {
        std::mem::take(&mut self.cost)
    }

    fn call(&mut self, operation: &str, arguments: &[HostValue]) -> Answer {
        let given = Given(arguments);
        // The operations that are not about a node.
        match operation {
            "root" => return Ok(handle(self.document.root())),
            "create" => {
                self.room_for(1)?;
                let tag = name(given.text(0)?)?;
                return Ok(handle(self.document.create_element(tag, Vec::new())));
            }
            "createText" => {
                self.room_for(1)?;
                return Ok(handle(self.document.create_text(given.text(0)?)));
            }
            "createComment" => {
                self.room_for(1)?;
                return Ok(handle(self.document.create_comment(given.text(0)?)));
            }
            "byId" => {
                self.spend(self.document.len() / 4);
                let id = given.text(0)?;
                return Ok(optional(self.document.element_by_id(id)));
            }
            "location" => return Ok(self.location()),
            "now" => return Ok(HostValue::Number(self.now().floor())),
            "wake" => {
                self.wake = given.number(0);
                return Ok(HostValue::Undefined);
            }
            "viewport" => {
                let sides = self.viewport.map(|v| HostValue::Number(f64::from(v)));
                return Ok(HostValue::List(sides.into()));
            }
            "alert" => {
                if self.alerts.len() < MAX_ALERTS {
                    let message = given.text(0)?;
                    self.alerts.push(message.chars().take(500).collect());
                }
                return Ok(HostValue::Undefined);
            }
            "report" => {
                tracing::warn!(target: "oxide::console", "uncaught {}", given.text(0)?);
                return Ok(HostValue::Undefined);
            }
            _ => {}
        }

        let node = given.node(&self.document, 0)?;
        let done = Ok(HostValue::Undefined);
        match operation {
            "type" => Ok(HostValue::Number(match self.document.data(node) {
                NodeData::Element(_) => 1.0,
                NodeData::Text(_) => 3.0,
                NodeData::Comment(_) => 8.0,
                NodeData::Document => 9.0,
                NodeData::Doctype { .. } => 10.0,
            })),
            "tag" => Ok(text(self.document.tag(node).unwrap_or_default())),
            "parent" => Ok(optional(self.document.parent(node))),
            "children" => {
                let elements = given.flag(1);
                let children = self.document.children(node);
                let list = handles(
                    children
                        .iter()
                        .copied()
                        .filter(|&n| !elements || self.document.element(n).is_some()),
                );
                self.spend(children.len());
                Ok(list)
            }
            "sibling" => {
                let forward = given.flag(1);
                let elements = given.flag(2);
                let Some(parent) = self.document.parent(node) else {
                    return Ok(HostValue::Null);
                };
                let siblings = self.document.children(parent);
                let at = siblings.iter().position(|&n| n == node).unwrap_or(0);
                let fits = |n: &&NodeId| !elements || self.document.element(**n).is_some();
                let found = if forward {
                    siblings[at + 1..].iter().find(fits)
                } else {
                    siblings[..at].iter().rev().find(fits)
                };
                let (found, count) = (found.copied(), siblings.len());
                self.spend(count / 8);
                Ok(optional(found))
            }
            "part" => {
                let tag = given.text(1)?;
                Ok(optional(self.child_named(node, tag)))
            }
            "text" => {
                let content = match self.document.data(node) {
                    NodeData::Comment(value) => value.clone(),
                    _ => self.document.text_content(node),
                };
                self.spend(content.len() / 16);
                Ok(text(content))
            }
            "setText" => {
                self.set_text(node, given.text(1)?)?;
                done
            }
            "attr" => Ok(self
                .document
                .element(node)
                .and_then(|e| e.attr(&given.text(1).ok()?.to_ascii_lowercase()))
                .map_or(HostValue::Null, text)),
            "attrNames" => {
                let element = self.document.element(node);
                let names = element.map_or(&[][..], |e| &e.attributes[..]);
                Ok(HostValue::List(
                    names.iter().map(|a| text(a.name.clone())).collect(),
                ))
            }
            "setAttr" => {
                let attribute = name(given.text(1)?)?;
                let value = given.text(2)?;
                self.spend(value.len() / 16);
                self.document.set_attribute(node, &attribute, value);
                if attribute == "onclick" {
                    self.document.listen(node);
                }
                done
            }
            "removeAttr" => {
                let attribute = given.text(1)?.to_ascii_lowercase();
                self.document.remove_attribute(node, &attribute);
                done
            }
            "insert" => {
                let child = given.node(&self.document, 1)?;
                let before = match arguments.get(2) {
                    Some(HostValue::Number(_)) => Some(given.node(&self.document, 2)?),
                    _ => None,
                };
                self.insert(node, child, before)?;
                done
            }
            "remove" => {
                if let Some(parent) = self.document.parent(node) {
                    self.spend(self.document.children(parent).len() / 8);
                    self.document.detach(node);
                }
                done
            }
            "markup" => {
                let markup = oxide_html::serialize(&self.document, node, given.flag(1));
                self.spend(markup.len() / 16);
                Ok(text(markup))
            }
            "setMarkup" => {
                self.set_markup(node, given.text(1)?)?;
                done
            }
            "clone" => {
                let deep = given.flag(1);
                let size = match deep {
                    true => 1 + self.document.descendants(node).count(),
                    false => 1,
                };
                self.room_for(size)?;
                self.spend(size);
                if self.document.element(node).is_none() && node == self.document.root() {
                    return Err("the document cannot be cloned".to_owned());
                }
                Ok(handle(self.document.clone_node(node, deep)))
            }
            "query" => {
                let selector = given.text(1)?;
                self.query(node, selector, given.flag(2))
            }
            "matches" => {
                let selectors = self.selectors(given.text(1)?)?;
                let matcher = Matcher::new(&self.document);
                let is = selectors.iter().any(|s| matcher.matches(node, s));
                Ok(HostValue::Boolean(is))
            }
            "listen" => {
                self.document.listen(node);
                done
            }
            "value" => self.value(node),
            "setValue" => {
                self.set_value(node, given.text(1)?);
                done
            }
            "checked" => Ok(HostValue::Boolean(self.forms.checked(&self.document, node))),
            "setChecked" => {
                let radio = control_kind(&self.document, node) == Some(ControlKind::Radio);
                // Picking a radio button unpicks the others in its group.
                if radio && given.flag(1) {
                    self.forms.activate_check(&self.document, node);
                } else {
                    self.forms.set_checked(node, given.flag(1));
                }
                self.forms_changed = true;
                done
            }
            _ => Err(format!("unknown operation {operation}")),
        }
    }
}
