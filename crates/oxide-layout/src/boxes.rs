//! Builds the box tree: what generates a block, and what flows as inline
//! content.

use std::sync::Arc;

use oxide_dom::{
    Document, Element, NodeData, NodeId,
    forms::{ControlKind, FormState, control_kind, labelled_control},
};
use oxide_style::{Color, ComputedStyle, Display, Float, Length, ListStyle, StyleTree};

use crate::{Control, ImageSizes, control, table};

#[derive(Debug)]
pub(crate) struct LayoutBox {
    pub node: Option<NodeId>,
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
            InlineItem::Anchor(_) | InlineItem::OutOfFlow(_) | InlineItem::Float(_) => false,
        })
    }
}

impl Builder<'_> {
    /// The node itself, if clicking its text should act on it: a link, a
    /// button, or the label of a control.
    fn target_of(&self, node: NodeId) -> Option<NodeId> {
        let element = self.doc.element(node)?;
        let target = match element.name.as_str() {
            "a" => element.attr("href").is_some(),
            "button" => true,
            "label" => labelled_control(self.doc, node).is_some(),
            _ => false,
        };
        target.then_some(node)
    }

    fn anchor_of(&self, node: NodeId) -> Option<NodeId> {
        let element = self.doc.element(node)?;
        let named = element.name == "a" && element.attr("name").is_some();
        (element.id().is_some() || named).then_some(node)
    }

    /// For an image that gets a box of its own, its natural size if known. One
    /// that has not loaded needs both sizes given, or its text is shown.
    fn replaced(&self, node: NodeId, style: &ComputedStyle) -> Option<Option<(f32, f32)>> {
        if self.doc.tag(node) != Some("img") {
            return None;
        }
        let natural = self.images.get(&node).copied();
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
        // A `<button>` is made of its children. Other controls are not.
        let made = kind.filter(|_| self.doc.tag(node) != Some("button"));
        // Grid items, like flex items, are blocks of their own.
        let flex = (style.display.is_flex() || style.display.is_grid()) && made.is_none();
        if let Some(kind) = made {
            pending.items = control::content(self.doc, self.forms, node, kind, &span);
        } else if flex {
            self.flex_items(node, &span, &mut blocks);
        } else {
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
        for &child in self.doc.children(node) {
            match self.doc.data(child) {
                NodeData::Text(content) => text
                    .items
                    .push(InlineItem::Text(content.clone(), span.clone())),
                NodeData::Element(element) => {
                    let Some(style) = self.styles.get(child) else {
                        continue;
                    };
                    flush(&mut text, &span.style, items);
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
        flush(&mut text, &span.style, items);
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
        for &child in self.doc.children(node) {
            match self.doc.data(child) {
                NodeData::Text(text) => pending
                    .items
                    .push(InlineItem::Text(text.clone(), span.clone())),
                NodeData::Element(_) => {
                    // No style means `display: none`.
                    let Some(style) = self.styles.get(child).cloned() else {
                        continue;
                    };
                    let marker = (style.display == Display::ListItem)
                        .then(|| {
                            if let Some(value) = self
                                .doc
                                .element(child)
                                .and_then(|e| e.attr("value"))
                                .and_then(|v| v.parse().ok())
                            {
                                ordinal = value;
                            }
                            let marker = marker_text(style.list_style, ordinal);
                            ordinal = ordinal.saturating_add(1);
                            marker
                        })
                        .flatten();
                    self.element(child, style, marker, span, pending, blocks);
                }
                _ => {}
            }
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

        let span = Span {
            background: if style.background.a > 0 {
                style.background
            } else {
                parent.background
            },
            target: self.target_of(node).or(parent.target),
            style,
        };
        if let Some(anchor) = self.anchor_of(node) {
            pending.items.push(InlineItem::Anchor(anchor));
        }
        // Percentages on inline margins and padding are ignored.
        let px = |length: Option<Length>| match length {
            Some(Length::Px(px)) => px,
            _ => 0.0,
        };
        let border = span.style.border_width();
        let before = px(span.style.margin.left) + px(Some(span.style.padding.left)) + border.left;
        let after = px(span.style.margin.right) + px(Some(span.style.padding.right)) + border.right;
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
            self.styles.get(child).is_some_and(|style| {
                !style.out_of_flow()
                    && style.float == Float::None
                    && match style.display {
                        Display::Inline => self.contains_block(child),
                        Display::InlineBlock
                        | Display::InlineFlex
                        | Display::InlineGrid
                        | Display::InlineTable => false,
                        _ => true,
                    }
            })
        })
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
        ListStyle::None => return None,
        ListStyle::Disc => "•".to_owned(),
        ListStyle::Circle => "◦".to_owned(),
        ListStyle::Square => "▪".to_owned(),
        ListStyle::Decimal => format!("{ordinal}."),
        ListStyle::LowerAlpha => format!("{}.", letter(b'a')),
        ListStyle::UpperAlpha => format!("{}.", letter(b'A')),
    })
}
