//! Builds the box tree: what generates a block, and what flows as inline
//! content.

use std::sync::Arc;

use oxide_dom::{
    Document, Element, NodeData, NodeId,
    forms::{ControlKind, FormState, control_kind, folded, labelled_control},
};
use oxide_style::{
    Color, ComputedStyle, Display, Float, Generated, Length, ListStyle, PseudoElement, StyleTree,
};

use crate::{Control, ImageSizes, control, table};

#[derive(Debug)]
pub(crate) struct LayoutBox {
    pub node: Option<NodeId>,
    /// Set for a `::before` or `::after` box, which has no node of its own.
    pub generated: Option<(NodeId, PseudoElement)>,
    pub style: Arc<ComputedStyle>,
    pub marker: Option<String>,
    pub content: BoxContent,
    /// Columns and rows a table cell covers.
    pub span: (u16, u16),
    pub control: Option<Control>,
}

#[derive(Debug)]
pub(crate) enum BoxContent {
    Blocks(Vec<LayoutBox>),
    Inline(Vec<InlineItem>),
    /// An image, with its own size if that is known.
    Replaced(Option<(f32, f32)>),
}

/// What inline content carries down from its ancestors.
#[derive(Debug, Clone)]
pub(crate) struct Span {
    pub style: Arc<ComputedStyle>,
    pub background: Color,
    pub target: Option<NodeId>,
}

#[derive(Debug)]
pub(crate) enum InlineItem {
    Text(String, Span),
    Break,
    /// Text the box must be wide enough for, though it is not shown.
    Room(String, Span),
    /// A positioned box, kept where it would have been.
    OutOfFlow(Box<LayoutBox>),
    Float(Box<LayoutBox>),
    /// An `inline-block`.
    Atomic(Box<LayoutBox>, Span),
    /// Horizontal margin and padding of an inline element.
    Gap(f32, Span),
    Anchor(NodeId),
    /// The text caret.
    Caret,
}

struct Builder<'a> {
    doc: &'a Document,
    styles: &'a StyleTree,
    images: &'a ImageSizes,
    forms: &'a FormState,
}

pub(crate) fn build(
    doc: &Document,
    styles: &StyleTree,
    images: &ImageSizes,
    forms: &FormState,
) -> Option<LayoutBox> {
    let builder = Builder {
        doc,
        styles,
        images,
        forms,
    };
    let root = doc
        .children(doc.root())
        .iter()
        .copied()
        .find(|&n| doc.element(n).is_some())?;
    let style = styles.get(root)?.clone();
    Some(builder.block(root, style, None, None))
}

/// Inline content waiting to be wrapped in a box.
#[derive(Default)]
struct Pending {
    items: Vec<InlineItem>,
}

impl Pending {
    /// Whether flushing would produce anything visible.
    fn has_content(&self) -> bool {
        self.items.iter().any(|item| match item {
            InlineItem::Text(text, span) => {
                !span.style.white_space.collapses_spaces()
                    || !text.chars().all(|c| c.is_ascii_whitespace())
            }
            InlineItem::Break | InlineItem::Atomic(..) => true,
            InlineItem::Gap(width, _) => *width != 0.0,
            InlineItem::Caret => true,
            InlineItem::Room(..)
            | InlineItem::Anchor(_)
            | InlineItem::OutOfFlow(_)
            | InlineItem::Float(_) => false,
        })
    }
}

impl Builder<'_> {
    /// The node itself, if clicking its text should act on it: a link, a
    /// button, the label of a control, or something a script listens to.
    fn target_of(&self, node: NodeId) -> Option<NodeId> {
        let element = self.doc.element(node)?;
        let target = match element.name.as_str() {
            "a" => element.attr("href").is_some(),
            "button" => true,
            "summary" => control_kind(self.doc, node).is_some(),
            "label" => labelled_control(self.doc, node).is_some(),
            _ => false,
        };
        (target || self.doc.hears_clicks(node)).then_some(node)
    }

    fn anchor_of(&self, node: NodeId) -> Option<NodeId> {
        let element = self.doc.element(node)?;
        let named = element.name == "a" && element.attr("name").is_some();
        (element.id().is_some() || named).then_some(node)
    }

    /// For an image that gets a box of its own, its natural size if known. One
    /// that has not loaded needs both sizes given, or its text is shown.
    fn replaced(&self, node: NodeId, style: &ComputedStyle) -> Option<Option<(f32, f32)>> {
        let natural = self.images.get(&node).copied();
        match self.doc.tag(node) {
            Some("img") => {}
            // What is inside is drawn, not laid out.
            Some("svg") => return Some(natural),
            _ => return None,
        }
        let sized = style.width.is_some() && style.height.is_some();
        (natural.is_some() || sized).then_some(natural)
    }

    fn block(
        &self,
        node: NodeId,
        style: Arc<ComputedStyle>,
        target: Option<NodeId>,
        marker: Option<String>,
    ) -> LayoutBox {
        let target = self.target_of(node).or(target);
        // Text directly in a block has no inline background of its own.
        let span = Span {
            style: style.clone(),
            background: Color::TRANSPARENT,
            target,
        };
        let mut blocks = Vec::new();
        let mut pending = Pending::default();
        let kind = control_kind(self.doc, node);
        // A `<button>` and a `<summary>` are made of their children. Other
        // controls are not.
        let made = kind.filter(|&kind| {
            self.doc.tag(node) != Some("button") && kind != ControlKind::Disclosure
        });
        // The triangle of a `<summary>` is part of its first line.
        if style.display == Display::ListItem
            && let Some(triangle) = match style.list_style {
                ListStyle::DisclosureClosed => Some("\u{25b8} "),
                ListStyle::DisclosureOpen => Some("\u{25be} "),
                _ => None,
            }
        {
            pending
                .items
                .push(InlineItem::Text(triangle.to_owned(), span.clone()));
        }
        // Grid items, like flex items, are blocks of their own.
        let flex = (style.display.is_flex() || style.display.is_grid()) && made.is_none();
        if let Some(kind) = made {
            pending.items = control::content(self.doc, self.forms, node, kind, &span);
        } else if flex {
            self.flex_items(node, &span, &mut blocks);
        } else if self.doc.tag(node) != Some("svg") {
            self.children(node, &span, &mut pending, &mut blocks);
        }
        // Tables and rows hold only boxes, so stray text is wrapped in one.
        let holds_boxes = made.is_none() && (flex || style.display.is_table_structure());
        let content = if blocks.is_empty() && !holds_boxes {
            BoxContent::Inline(pending.items)
        } else {
            flush(&mut pending, &span.style, &mut blocks);
            BoxContent::Blocks(blocks)
        };
        let covers = |attribute: &str, most: u16| {
            (style.display == Display::TableCell)
                .then(|| self.doc.element(node)?.attr(attribute)?.trim().parse().ok())
                .flatten()
                .unwrap_or(1_u16)
                .clamp(1, most)
        };
        let cell_span = (covers("colspan", 100), covers("rowspan", 1000));
        let control = kind.map(|kind| control::describe(self.doc, self.forms, node, kind, &style));
        let content = match self.replaced(node, &style) {
            Some(natural) => BoxContent::Replaced(natural),
            None if matches!(kind, Some(ControlKind::Checkbox | ControlKind::Radio)) => {
                BoxContent::Replaced(Some(control::CHECK_SIZE))
            }
            None => content,
        };
        let mut built = LayoutBox {
            node: Some(node),
            generated: None,
            style,
            marker,
            content,
            span: cell_span,
            control,
        };
        if built.style.display.is_table() && built.style.border_collapse {
            table::collapse_borders(&mut built);
        }
        built
    }

    /// Every child of a flex container is an item: elements as blocks, and
    /// each run of text wrapped in one.
    fn flex_items(&self, node: NodeId, span: &Span, items: &mut Vec<LayoutBox>) {
        let mut text = Pending::default();
        self.collect_items(node, span, &mut text, items);
        flush(&mut text, &span.style, items);
    }

    /// What an element's children inherit when it has no box of its own.
    fn unboxed(&self, node: NodeId, style: &ComputedStyle, parent: &Span) -> Span {
        Span {
            style: Arc::new(ComputedStyle::inherited(style)),
            background: parent.background,
            target: self.target_of(node).or(parent.target),
        }
    }

    fn collect_items(
        &self,
        node: NodeId,
        span: &Span,
        text: &mut Pending,
        items: &mut Vec<LayoutBox>,
    ) {
        let item = |which| {
            let made = self.styles.generated(node, which)?;
            let mut style = made.style.as_ref().clone();
            style.blockify();
            style.float = Float::None;
            Some(generated_box(
                (node, which),
                made,
                Arc::new(style),
                span.target,
            ))
        };
        if let Some(before) = item(PseudoElement::Before) {
            flush(text, &span.style, items);
            items.push(before);
        }
        let shown = folded(self.doc, node);
        for &child in self.doc.children(node) {
            if shown.is_some_and(|only| only != Some(child)) {
                continue;
            }
            match self.doc.data(child) {
                NodeData::Text(content) => text
                    .items
                    .push(InlineItem::Text(content.clone(), span.clone())),
                NodeData::Element(element) => {
                    let Some(style) = self.styles.get(child) else {
                        continue;
                    };
                    if style.display == Display::Contents {
                        let inner = self.unboxed(child, style, span);
                        text.items
                            .extend(self.anchor_of(child).map(InlineItem::Anchor));
                        self.collect_items(child, &inner, text, items);
                        continue;
                    }
                    flush(text, &span.style, items);
                    let mut style = style.as_ref().clone();
                    style.blockify();
                    style.float = Float::None;
                    let style = Arc::new(style);
                    let mut item = self.block(child, style.clone(), span.target, None);
                    let replaced = Span {
                        style,
                        background: Color::TRANSPARENT,
                        target: span.target,
                    };
                    if let Some(content) = replacement(element, &replaced)
                        && !matches!(item.content, BoxContent::Replaced(_))
                    {
                        item.content = BoxContent::Inline(content);
                    }
                    items.push(item);
                }
                _ => {}
            }
        }
        if let Some(after) = item(PseudoElement::After) {
            flush(text, &span.style, items);
            items.push(after);
        }
    }

    fn children(
        &self,
        node: NodeId,
        span: &Span,
        pending: &mut Pending,
        blocks: &mut Vec<LayoutBox>,
    ) {
        let mut ordinal = self
            .doc
            .element(node)
            .and_then(|e| e.attr("start"))
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(1);
        self.flow(node, span, pending, blocks, &mut ordinal);
    }

    /// Adds what is inside `node` to the flow. `ordinal` numbers list items.
    fn flow(
        &self,
        node: NodeId,
        span: &Span,
        pending: &mut Pending,
        blocks: &mut Vec<LayoutBox>,
        ordinal: &mut i64,
    ) {
        self.generated(node, PseudoElement::Before, span, pending, blocks);
        let shown = folded(self.doc, node);
        for &child in self.doc.children(node) {
            if shown.is_some_and(|only| only != Some(child)) {
                continue;
            }
            match self.doc.data(child) {
                NodeData::Text(text) => pending
                    .items
                    .push(InlineItem::Text(text.clone(), span.clone())),
                NodeData::Element(_) => {
                    // No style means `display: none`.
                    let Some(style) = self.styles.get(child).cloned() else {
                        continue;
                    };
                    if style.display == Display::Contents {
                        let inner = self.unboxed(child, &style, span);
                        pending
                            .items
                            .extend(self.anchor_of(child).map(InlineItem::Anchor));
                        self.flow(child, &inner, pending, blocks, ordinal);
                        continue;
                    }
                    let marker = (style.display == Display::ListItem)
                        .then(|| {
                            if let Some(value) = self
                                .doc
                                .element(child)
                                .and_then(|e| e.attr("value"))
                                .and_then(|v| v.parse().ok())
                            {
                                *ordinal = value;
                            }
                            let marker = marker_text(style.list_style, *ordinal);
                            *ordinal = ordinal.saturating_add(1);
                            marker
                        })
                        .flatten();
                    self.element(child, style, marker, span, pending, blocks);
                }
                _ => {}
            }
        }
        self.generated(node, PseudoElement::After, span, pending, blocks);
    }

    /// Adds an element's `::before` or `::after` box, if it has one.
    fn generated(
        &self,
        node: NodeId,
        which: PseudoElement,
        parent: &Span,
        pending: &mut Pending,
        blocks: &mut Vec<LayoutBox>,
    ) {
        let Some(made) = self.styles.generated(node, which) else {
            return;
        };
        let mut style = made.style.clone();
        if style.display == Display::Contents {
            style = Arc::new(ComputedStyle::inherited(&style));
        }
        let boxed = || {
            Box::new(generated_box(
                (node, which),
                made,
                made.style.clone(),
                parent.target,
            ))
        };
        if style.out_of_flow() {
            pending.items.push(InlineItem::OutOfFlow(boxed()));
        } else if style.float != Float::None {
            pending.items.push(InlineItem::Float(boxed()));
        } else if style.display.is_atomic() {
            pending
                .items
                .push(InlineItem::Atomic(boxed(), parent.clone()));
        } else if style.display == Display::Inline {
            let span = inline_span(style, parent, parent.target);
            let (before, after) = inline_gaps(&span.style);
            if before != 0.0 {
                pending.items.push(InlineItem::Gap(before, span.clone()));
            }
            if !made.text.is_empty() {
                pending
                    .items
                    .push(InlineItem::Text(made.text.clone(), span.clone()));
            }
            if after != 0.0 {
                pending.items.push(InlineItem::Gap(after, span));
            }
        } else {
            flush(pending, &parent.style, blocks);
            blocks.push(*boxed());
        }
    }

    fn element(
        &self,
        node: NodeId,
        style: Arc<ComputedStyle>,
        marker: Option<String>,
        parent: &Span,
        pending: &mut Pending,
        blocks: &mut Vec<LayoutBox>,
    ) {
        let Some(element) = self.doc.element(node) else {
            return;
        };
        if style.out_of_flow() || style.float != Float::None {
            let out = style.out_of_flow();
            let taken = Box::new(self.block(node, style, parent.target, marker));
            pending.items.push(if out {
                InlineItem::OutOfFlow(taken)
            } else {
                InlineItem::Float(taken)
            });
            return;
        }
        // An image or control in a line is a box in it, like an `inline-block`.
        let image = style.display == Display::Inline
            && (self.replaced(node, &style).is_some() || control_kind(self.doc, node).is_some());
        if style.display.is_atomic() || image {
            if let Some(anchor) = self.anchor_of(node) {
                pending.items.push(InlineItem::Anchor(anchor));
            }
            let atomic = self.block(node, style, parent.target, marker);
            pending
                .items
                .push(InlineItem::Atomic(Box::new(atomic), parent.clone()));
            return;
        }
        let inline = style.display == Display::Inline;
        if !inline || self.contains_block(node) {
            flush(pending, &parent.style, blocks);
            blocks.push(self.block(node, style, parent.target, marker));
            return;
        }

        let target = self.target_of(node).or(parent.target);
        let span = inline_span(style, parent, target);
        if let Some(anchor) = self.anchor_of(node) {
            pending.items.push(InlineItem::Anchor(anchor));
        }
        let (before, after) = inline_gaps(&span.style);
        if before != 0.0 {
            pending.items.push(InlineItem::Gap(before, span.clone()));
        }
        match replacement(element, &span) {
            Some(content) => pending.items.extend(content),
            None => self.children(node, &span, pending, blocks),
        }
        if after != 0.0 {
            pending.items.push(InlineItem::Gap(after, span));
        }
    }

    /// Whether an inline element has block-level content, which makes it behave
    /// as a block here.
    fn contains_block(&self, node: NodeId) -> bool {
        self.doc.children(node).iter().any(|&child| {
            self.styles
                .get(child)
                .is_some_and(|style| match style.display {
                    Display::Contents => self.contains_block(child),
                    _ if style.out_of_flow() || style.float != Float::None => false,
                    Display::Inline => self.contains_block(child),
                    Display::InlineBlock
                    | Display::InlineFlex
                    | Display::InlineGrid
                    | Display::InlineTable => false,
                    _ => true,
                })
        })
    }
}

/// What the content of an inline box carries.
fn inline_span(style: Arc<ComputedStyle>, parent: &Span, target: Option<NodeId>) -> Span {
    Span {
        background: if style.background.a > 0 {
            style.background
        } else {
            parent.background
        },
        target,
        style,
    }
}

/// The room an inline box takes before and after its content. Percentages on
/// its margins and padding are ignored.
fn inline_gaps(style: &ComputedStyle) -> (f32, f32) {
    let px = |length: Option<Length>| match length {
        Some(Length::Px(px)) => px,
        _ => 0.0,
    };
    let border = style.border_width();
    (
        px(style.margin.left) + px(Some(style.padding.left)) + border.left,
        px(style.margin.right) + px(Some(style.padding.right)) + border.right,
    )
}

/// A `::before` or `::after` box that is not part of a line of text.
fn generated_box(
    of: (NodeId, PseudoElement),
    made: &Generated,
    style: Arc<ComputedStyle>,
    target: Option<NodeId>,
) -> LayoutBox {
    // A generated box holds only text, so it is never laid out as a table.
    let mut style = style;
    if style.display == Display::InlineTable {
        Arc::make_mut(&mut style).display = Display::InlineBlock;
    } else if style.display == Display::Contents
        || style.display.is_table()
        || style.display.is_table_structure()
    {
        Arc::make_mut(&mut style).display = Display::Block;
    }
    let span = Span {
        style: style.clone(),
        background: Color::TRANSPARENT,
        target,
    };
    let text = (!made.text.is_empty()).then(|| InlineItem::Text(made.text.clone(), span));
    LayoutBox {
        node: None,
        generated: Some(of),
        style,
        marker: None,
        content: BoxContent::Inline(text.into_iter().collect()),
        span: (1, 1),
        control: None,
    }
}

/// What stands in for an element whose content is not its children. Images
/// that have not loaded show their text.
fn replacement(element: &Element, span: &Span) -> Option<Vec<InlineItem>> {
    let text = match element.name.as_str() {
        "br" => return Some(vec![InlineItem::Break]),
        "img" => element
            .attr("alt")
            .filter(|a| !a.is_empty())
            .map(|alt| format!("[{alt}]")),
        _ => return None,
    };
    Some(
        text.map(|text| InlineItem::Text(text, span.clone()))
            .into_iter()
            .collect(),
    )
}

/// Wraps pending inline content in an anonymous block.
fn flush(pending: &mut Pending, parent: &Arc<ComputedStyle>, blocks: &mut Vec<LayoutBox>) {
    if !pending.has_content() {
        // Positioned and floated boxes stand alone here. Anchors must survive
        // for fragment navigation.
        for item in std::mem::take(&mut pending.items) {
            match item {
                InlineItem::OutOfFlow(taken) | InlineItem::Float(taken) => blocks.push(*taken),
                InlineItem::Anchor(_) => pending.items.push(item),
                _ => {}
            }
        }
        return;
    }
    let mut style = ComputedStyle::inherited(parent);
    style.display = Display::Block;
    blocks.push(LayoutBox {
        node: None,
        generated: None,
        style: Arc::new(style),
        marker: None,
        content: BoxContent::Inline(std::mem::take(&mut pending.items)),
        span: (1, 1),
        control: None,
    });
}

fn marker_text(style: ListStyle, ordinal: i64) -> Option<String> {
    let letter = |base: u8| {
        u8::try_from(ordinal)
            .ok()
            .filter(|n| (1..=26).contains(n))
            .map_or_else(|| ordinal.to_string(), |n| char::from(base + n - 1).into())
    };
    Some(match style {
        // Drawn in the line, not beside it.
        ListStyle::None | ListStyle::DisclosureClosed | ListStyle::DisclosureOpen => return None,
        ListStyle::Disc => "•".to_owned(),
        ListStyle::Circle => "◦".to_owned(),
        ListStyle::Square => "▪".to_owned(),
        ListStyle::Decimal => format!("{ordinal}."),
        ListStyle::LowerAlpha => format!("{}.", letter(b'a')),
        ListStyle::UpperAlpha => format!("{}.", letter(b'A')),
    })
}
