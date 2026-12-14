//! Oxide's document tree.
//!
//! Nodes live in an arena owned by [`Document`] and are addressed by
//! [`NodeId`], so the tree needs no reference counting, interior mutability or
//! `unsafe`. Ids are never reused: a removed node stays in the arena, detached,
//! until the document is dropped. Scripts can churn the tree, so whoever lets
//! them must limit how many nodes they make.
//!
//! A `NodeId` is only meaningful for the document that created it.

pub mod forms;

/// Handle to a node inside one [`Document`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(u32);

impl NodeId {
    /// Position of the node in its document's arena, for side tables.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// Lower-case tag name.
    pub name: String,
    pub attributes: Vec<Attribute>,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|a| a.name == name)
            .map(|a| a.value.as_str())
    }

    pub fn id(&self) -> Option<&str> {
        self.attr("id")
    }

    pub fn classes(&self) -> impl Iterator<Item = &str> {
        self.attr("class").unwrap_or("").split_ascii_whitespace()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeData {
    Document,
    Doctype { name: String },
    Element(Element),
    Text(String),
    Comment(String),
}

#[derive(Debug, Clone)]
struct Node {
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    data: NodeData,
    /// A script acts on clicks here.
    listens: bool,
}

/// Why a tree mutation was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomError {
    /// The move would make a node its own ancestor.
    Cycle,
    /// The document node cannot be moved.
    MoveDocument,
    /// The reference node is not a child of the given parent.
    NotAChild,
    /// The target node type cannot have children.
    Leaf,
}

impl std::fmt::Display for DomError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            DomError::Cycle => "node would become its own ancestor",
            DomError::MoveDocument => "the document node cannot be moved",
            DomError::NotAChild => "reference node is not a child of the parent",
            DomError::Leaf => "this node type cannot have children",
        })
    }
}

impl std::error::Error for DomError {}

#[derive(Debug, Clone)]
pub struct Document {
    nodes: Vec<Node>,
    revision: u64,
    /// Whether any node listens, so that pages without scripts pay nothing.
    listening: bool,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Self {
            nodes: vec![Node {
                parent: None,
                children: Vec::new(),
                data: NodeData::Document,
                listens: false,
            }],
            revision: 0,
            listening: false,
        }
    }

    pub fn root(&self) -> NodeId {
        NodeId(0)
    }

    /// Number of nodes ever created, including detached ones.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// A document always holds at least its document node.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// Increases on every mutation. Consumers compare it to decide whether
    /// style and layout are stale.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The node at `index` in the arena, as [`NodeId::index`] gave it.
    pub fn node(&self, index: usize) -> Option<NodeId> {
        u32::try_from(index)
            .ok()
            .filter(|_| index < self.nodes.len())
            .map(NodeId)
    }

    /// Records that a script acts on clicks on the node or inside it.
    pub fn listen(&mut self, id: NodeId) {
        // A page is laid out again so that the node can be clicked.
        if !std::mem::replace(&mut self.nodes[id.index()].listens, true) {
            self.revision += 1;
        }
        self.listening = true;
    }

    /// Whether a click on the node may be acted on by a script, there or
    /// further out.
    pub fn hears_clicks(&self, id: NodeId) -> bool {
        self.listening
            && std::iter::once(id)
                .chain(self.ancestors(id))
                .any(|n| self.nodes[n.index()].listens)
    }

    /// How many levels of nodes there are below `id`.
    pub fn height(&self, id: NodeId) -> usize {
        let mut deepest = 0;
        let mut waiting = vec![(id, 0)];
        while let Some((node, depth)) = waiting.pop() {
            deepest = deepest.max(depth);
            waiting.extend(self.children(node).iter().map(|&c| (c, depth + 1)));
        }
        deepest
    }

    /// A detached copy of a node of `from`, with what is below it if `deep`.
    pub fn import(&mut self, from: &Document, node: NodeId, deep: bool) -> NodeId {
        let copy = self.create(from.data(node).clone());
        let mut waiting = vec![(node, copy)];
        while let Some((source, into)) = waiting.pop() {
            if !deep {
                break;
            }
            for &child in from.children(source) {
                let made = self.create(from.data(child).clone());
                self.nodes[made.index()].parent = Some(into);
                self.nodes[into.index()].children.push(made);
                waiting.push((child, made));
            }
        }
        copy
    }

    /// A detached copy of a node of this document.
    pub fn clone_node(&mut self, node: NodeId, deep: bool) -> NodeId {
        let mut list = vec![node];
        if deep {
            list.extend(self.descendants(node));
        }
        let mut copies = std::collections::HashMap::new();
        // Parents come before what is in them, and siblings in their order.
        for source in list {
            let data = self.data(source).clone();
            let copy = self.create(data);
            copies.insert(source, copy);
            self.nodes[copy.index()].listens = self.nodes[source.index()].listens;
            if source != node
                && let Some(&parent) = self.parent(source).and_then(|p| copies.get(&p))
            {
                self.nodes[copy.index()].parent = Some(parent);
                self.nodes[parent.index()].children.push(copy);
            }
        }
        copies[&node]
    }

    /// Replaces the text of a text or comment node. Returns false for any
    /// other node.
    pub fn set_text(&mut self, id: NodeId, text: &str) -> bool {
        match &mut self.nodes[id.index()].data {
            NodeData::Text(existing) | NodeData::Comment(existing) => {
                if existing != text {
                    text.clone_into(existing);
                    self.revision += 1;
                }
                true
            }
            _ => false,
        }
    }

    pub fn data(&self, id: NodeId) -> &NodeData {
        &self.nodes[id.index()].data
    }

    pub fn element(&self, id: NodeId) -> Option<&Element> {
        match self.data(id) {
            NodeData::Element(element) => Some(element),
            _ => None,
        }
    }

    /// Tag name, or `None` for non-elements.
    pub fn tag(&self, id: NodeId) -> Option<&str> {
        self.element(id).map(|e| e.name.as_str())
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.nodes[id.index()].parent
    }

    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.nodes[id.index()].children
    }

    /// Parent, grandparent and so on, nearest first.
    pub fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.parent(id), |&n| self.parent(n))
    }

    /// The nodes below `id` in document order, not including `id`.
    pub fn descendants(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let mut stack: Vec<NodeId> = self.children(id).iter().rev().copied().collect();
        std::iter::from_fn(move || {
            let next = stack.pop()?;
            stack.extend(self.children(next).iter().rev().copied());
            Some(next)
        })
    }

    fn create(&mut self, data: NodeData) -> NodeId {
        let id = NodeId(u32::try_from(self.nodes.len()).expect("fewer than 2^32 nodes"));
        self.nodes.push(Node {
            parent: None,
            children: Vec::new(),
            data,
            listens: false,
        });
        id
    }

    pub fn create_element(
        &mut self,
        name: impl Into<String>,
        attributes: Vec<Attribute>,
    ) -> NodeId {
        self.create(NodeData::Element(Element {
            name: name.into(),
            attributes,
        }))
    }

    pub fn create_text(&mut self, text: impl Into<String>) -> NodeId {
        self.create(NodeData::Text(text.into()))
    }

    pub fn create_comment(&mut self, text: impl Into<String>) -> NodeId {
        self.create(NodeData::Comment(text.into()))
    }

    pub fn create_doctype(&mut self, name: impl Into<String>) -> NodeId {
        self.create(NodeData::Doctype { name: name.into() })
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) -> Result<(), DomError> {
        self.insert(parent, child, None)
    }

    pub fn insert_before(
        &mut self,
        parent: NodeId,
        child: NodeId,
        reference: NodeId,
    ) -> Result<(), DomError> {
        self.insert(parent, child, Some(reference))
    }

    fn insert(
        &mut self,
        parent: NodeId,
        child: NodeId,
        before: Option<NodeId>,
    ) -> Result<(), DomError> {
        if child == self.root() {
            return Err(DomError::MoveDocument);
        }
        if !matches!(self.data(parent), NodeData::Document | NodeData::Element(_)) {
            return Err(DomError::Leaf);
        }
        if child == parent || self.ancestors(parent).any(|a| a == child) {
            return Err(DomError::Cycle);
        }
        if let Some(reference) = before {
            if self.parent(reference) != Some(parent) {
                return Err(DomError::NotAChild);
            }
            if reference == child {
                return Ok(());
            }
        }
        self.detach(child);
        let siblings = &mut self.nodes[parent.index()].children;
        let at = before
            .and_then(|r| siblings.iter().position(|&n| n == r))
            .unwrap_or(siblings.len());
        siblings.insert(at, child);
        self.nodes[child.index()].parent = Some(parent);
        self.revision += 1;
        Ok(())
    }

    /// Removes a node from its parent. Does nothing if it has none.
    pub fn detach(&mut self, id: NodeId) {
        if let Some(parent) = self.nodes[id.index()].parent.take() {
            self.nodes[parent.index()].children.retain(|&n| n != id);
            self.revision += 1;
        }
    }

    /// Removes everything in a node.
    pub fn clear(&mut self, id: NodeId) {
        let children = std::mem::take(&mut self.nodes[id.index()].children);
        for &child in &children {
            self.nodes[child.index()].parent = None;
        }
        self.revision += u64::from(!children.is_empty());
    }

    /// Appends to a text node. Returns false for any other node.
    pub fn append_text(&mut self, id: NodeId, text: &str) -> bool {
        let NodeData::Text(existing) = &mut self.nodes[id.index()].data else {
            return false;
        };
        existing.push_str(text);
        self.revision += 1;
        true
    }

    /// Sets an attribute. Returns false for non-elements.
    pub fn set_attribute(&mut self, id: NodeId, name: &str, value: &str) -> bool {
        let NodeData::Element(element) = &mut self.nodes[id.index()].data else {
            return false;
        };
        match element.attributes.iter_mut().find(|a| a.name == name) {
            Some(attribute) => value.clone_into(&mut attribute.value),
            None => element.attributes.push(Attribute {
                name: name.to_owned(),
                value: value.to_owned(),
            }),
        }
        self.revision += 1;
        true
    }

    pub fn remove_attribute(&mut self, id: NodeId, name: &str) -> bool {
        let NodeData::Element(element) = &mut self.nodes[id.index()].data else {
            return false;
        };
        let before = element.attributes.len();
        element.attributes.retain(|a| a.name != name);
        let removed = element.attributes.len() != before;
        self.revision += u64::from(removed);
        removed
    }

    /// Concatenated text of all text nodes at or below `id`.
    pub fn text_content(&self, id: NodeId) -> String {
        std::iter::once(id)
            .chain(self.descendants(id))
            .filter_map(|n| match self.data(n) {
                NodeData::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// First attached element with the given `id` attribute.
    pub fn element_by_id(&self, id: &str) -> Option<NodeId> {
        self.descendants(self.root())
            .find(|&n| self.element(n).and_then(Element::id) == Some(id))
    }

    /// Attached elements with the given tag name, in document order.
    pub fn elements_by_tag<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = NodeId> + 'a {
        self.descendants(self.root())
            .filter(move |&n| self.tag(n) == Some(tag))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(doc: &mut Document, parent: NodeId, name: &str) -> NodeId {
        let id = doc.create_element(name, Vec::new());
        doc.append_child(parent, id).unwrap();
        id
    }

    #[test]
    fn descendants_are_in_document_order() {
        let mut doc = Document::new();
        let root = doc.root();
        let html = element(&mut doc, root, "html");
        let head = element(&mut doc, html, "head");
        let body = element(&mut doc, html, "body");
        let title = element(&mut doc, head, "title");
        let p = element(&mut doc, body, "p");
        let order: Vec<_> = doc.descendants(root).collect();
        assert_eq!(order, [html, head, title, body, p]);
    }

    #[test]
    fn moving_a_node_removes_it_from_its_old_parent() {
        let mut doc = Document::new();
        let root = doc.root();
        let a = element(&mut doc, root, "div");
        let b = element(&mut doc, root, "div");
        let child = element(&mut doc, a, "span");
        doc.append_child(b, child).unwrap();
        assert!(doc.children(a).is_empty());
        assert_eq!(doc.children(b), [child]);
        assert_eq!(doc.parent(child), Some(b));
    }

    #[test]
    fn insert_before_orders_siblings() {
        let mut doc = Document::new();
        let root = doc.root();
        let parent = element(&mut doc, root, "ul");
        let second = element(&mut doc, parent, "li");
        let first = doc.create_element("li", Vec::new());
        doc.insert_before(parent, first, second).unwrap();
        assert_eq!(doc.children(parent), [first, second]);
        doc.insert_before(parent, first, first).unwrap();
        assert_eq!(doc.children(parent), [first, second]);
    }

    #[test]
    fn invalid_mutations_are_refused_and_leave_the_tree_alone() {
        let mut doc = Document::new();
        let root = doc.root();
        let outer = element(&mut doc, root, "div");
        let inner = element(&mut doc, outer, "div");
        let text = doc.create_text("x");
        let revision = doc.revision();
        assert_eq!(doc.append_child(inner, outer), Err(DomError::Cycle));
        assert_eq!(doc.append_child(outer, outer), Err(DomError::Cycle));
        assert_eq!(doc.append_child(outer, root), Err(DomError::MoveDocument));
        assert_eq!(doc.append_child(text, inner), Err(DomError::Leaf));
        assert_eq!(
            doc.insert_before(inner, text, outer),
            Err(DomError::NotAChild)
        );
        assert_eq!(doc.revision(), revision);
        assert_eq!(doc.parent(inner), Some(outer));
    }

    #[test]
    fn copies_and_listeners() {
        let mut doc = Document::new();
        let root = doc.root();
        let list = element(&mut doc, root, "ul");
        let item = element(&mut doc, list, "li");
        let text = doc.create_text("one");
        doc.append_child(item, text).unwrap();
        assert!(!doc.hears_clicks(text));
        doc.listen(list);
        assert!(doc.hears_clicks(text) && !doc.hears_clicks(root));
        assert_eq!(doc.height(list), 2);

        let shallow = doc.clone_node(list, false);
        assert!(doc.children(shallow).is_empty() && doc.parent(shallow).is_none());
        let deep = doc.clone_node(list, true);
        assert_eq!(doc.text_content(deep), "one");
        assert_eq!(doc.height(deep), 2);
        assert!(doc.hears_clicks(deep));

        let mut other = Document::new();
        let copy = other.import(&doc, list, true);
        assert_eq!(other.text_content(copy), "one");
        assert_eq!(other.node(copy.index()), Some(copy));
        assert_eq!(other.node(other.len()), None);
        assert!(doc.set_text(text, "two") && !doc.set_text(list, "no"));
        assert_eq!(doc.text_content(list), "two");
    }

    #[test]
    fn attributes_text_and_queries() {
        let mut doc = Document::new();
        let root = doc.root();
        let p = element(&mut doc, root, "p");
        let hello = doc.create_text("Hello ");
        let em = element(&mut doc, p, "em");
        doc.insert_before(p, hello, em).unwrap();
        let world = doc.create_text("wor");
        doc.append_child(em, world).unwrap();
        assert!(doc.append_text(world, "ld"));
        assert!(doc.set_attribute(p, "id", "greeting"));
        assert!(doc.set_attribute(p, "class", " a  b "));
        assert_eq!(doc.text_content(p), "Hello world");
        assert_eq!(doc.element_by_id("greeting"), Some(p));
        assert_eq!(
            doc.element(p).unwrap().classes().collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert!(doc.remove_attribute(p, "id"));
        assert!(!doc.remove_attribute(p, "id"));
        assert_eq!(doc.element_by_id("greeting"), None);
        doc.detach(p);
        assert_eq!(doc.elements_by_tag("p").count(), 0);
    }
}
