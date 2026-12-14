//! Selector matching, the cascade and computed values.

mod background;
mod calc;
mod colors;
mod computed;
mod generated;
mod gradient;
mod grid;
mod layers;
mod logical;
mod matching;
mod properties;
mod svg;
mod transform;
mod values;

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock},
};

use oxide_css::{
    ContainerQuery, ContainerSize, Declaration, MediaContext, PseudoClass, Rule, Selector,
    Stylesheet, Support, Token, parse_declarations,
};
use oxide_dom::{Document, NodeData, NodeId, forms::folded};

pub use background::{Background, BackgroundImage, BackgroundLayer, BackgroundSize};
pub use computed::{
    Align, Border, Clear, ComputedStyle, ContainerType, CustomProperties, Decoration, Display,
    Distribution, Edges, FlexDirection, FlexStyle, FlexWrap, Float, FontFamily, LineHeight,
    ListStyle, Overflow, Position, TextAlign, TextTransform, VerticalAlign, WhiteSpace,
};
pub use generated::Generated;
pub use gradient::{Direction, Extent, Gradient, GradientShape, Stop};
pub use grid::{
    Area, AutoRepeat, Breadth, GridLine, GridStyle, LineName, MAX_TRACKS, RepeatKind, Template,
    Track,
};
pub use matching::{Matcher, matches};
pub use oxide_css::PseudoElement;
pub use svg::{LineCap, LineJoin, Paint, SvgStyle};
pub use transform::{Step, Transform};
pub use values::{Color, Length, Linear};

use layers::{Layers, UNLAYERED};
use properties::{Context, apply, expand, supports};

static USER_AGENT: LazyLock<Stylesheet> =
    LazyLock::new(|| Stylesheet::parse(include_str!("ua.css")));

/// Added for pages with no doctype, which were written for browsers where a
/// table did not take these from its surroundings.
static QUIRKS: LazyLock<Stylesheet> = LazyLock::new(|| {
    Stylesheet::parse(
        "table { font-size: medium; font-weight: normal; font-style: normal;
                 white-space: normal; line-height: normal; text-align: left }",
    )
});

/// Longest value, in tokens, that `var()` substitution may produce. Stops
/// properties that double each other from exhausting memory.
const MAX_SUBSTITUTED: usize = 4096;

/// Computed styles for every element attached to a document.
pub struct StyleTree {
    /// Whether any rule waits on the size of a container.
    asks_about_containers: bool,
    styles: Vec<Option<Arc<ComputedStyle>>>,
    generated: HashMap<(NodeId, PseudoElement), Generated>,
}

impl StyleTree {
    /// Whether the styles depend on the sizes given for containers, so that a
    /// layout which finds other sizes calls for computing them again.
    pub fn asks_about_containers(&self) -> bool {
        self.asks_about_containers
    }

    /// `None` for non-elements and elements inside `display: none`.
    pub fn get(&self, node: NodeId) -> Option<&Arc<ComputedStyle>> {
        self.styles.get(node.index())?.as_ref()
    }

    /// The box added before or after an element's content.
    pub fn generated(&self, node: NodeId, which: PseudoElement) -> Option<&Generated> {
        self.generated.get(&(node, which))
    }
}

/// Where a declaration ranks in the cascade, lowest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    UserAgent,
    Hint,
    Author,
    Inline,
    AuthorImportant,
    InlineImportant,
    UserAgentImportant,
}

struct Candidate<'a> {
    selector: &'a Selector,
    declarations: &'a [Declaration],
    containers: &'a [Arc<ContainerQuery>],
    user_agent: bool,
    /// The rank of the rule's cascade layer.
    layer: u32,
    order: usize,
}

/// Rules filed by the most selective part of their subject, so that each
/// element only tests rules that could match it.
#[derive(Default)]
struct RuleIndex<'a> {
    /// Which part of an element the rules here style.
    part: Option<PseudoElement>,
    by_id: HashMap<&'a str, Vec<Candidate<'a>>>,
    by_class: HashMap<&'a str, Vec<Candidate<'a>>>,
    by_tag: HashMap<&'a str, Vec<Candidate<'a>>>,
    other: Vec<Candidate<'a>>,
    count: usize,
}

impl<'a> RuleIndex<'a> {
    fn add(
        &mut self,
        sheet: &'a Stylesheet,
        user_agent: bool,
        media: &MediaContext,
        layers: &Layers,
    ) {
        for rule in &sheet.rules {
            if !rule.media.iter().all(|m| m.matches(media)) || !supported(rule) {
                continue;
            }
            let layer = layers.rank(rule.layer.as_ref());
            for selector in rule.selectors.iter() {
                if selector.pseudo_element != self.part {
                    continue;
                }
                // A rule whose subject is all in one `:is()` or `:where()` is
                // filed by what that asks for.
                let mut subject = &selector.subject;
                if subject.ids.is_empty()
                    && subject.classes.is_empty()
                    && subject.tag.is_none()
                    && let Some(only) = subject.pseudos.iter().find_map(|p| match p {
                        PseudoClass::Any(list) if list.len() == 1 => Some(&list[0]),
                        _ => None,
                    })
                {
                    subject = &only.subject;
                }
                let list = if let Some(id) = subject.ids.first() {
                    self.by_id.entry(id).or_default()
                } else if let Some(class) = subject.classes.first() {
                    self.by_class.entry(class).or_default()
                } else if let Some(tag) = &subject.tag {
                    self.by_tag.entry(tag).or_default()
                } else {
                    &mut self.other
                };
                list.push(Candidate {
                    selector,
                    declarations: &rule.declarations,
                    containers: &rule.containers,
                    user_agent,
                    layer,
                    order: self.count,
                });
                self.count += 1;
            }
        }
    }

    /// Every declaration that applies to an element, weakest first.
    /// `hints` come from presentational attributes and `inline` from `style`.
    fn cascade<'b>(
        &self,
        matcher: &Matcher,
        node: NodeId,
        hints: &'b [Declaration],
        inline: &'b [Declaration],
        contained: &dyn Fn(&[Arc<ContainerQuery>]) -> bool,
    ) -> Vec<&'b Declaration>
    where
        'a: 'b,
    {
        let Some(element) = matcher.doc.element(node) else {
            return Vec::new();
        };
        let none = (0, 0, 0);
        type Ranked<'b> = (Level, u32, oxide_css::Specificity, usize, &'b Declaration);
        let mut matched: Vec<Ranked<'b>> = hints
            .iter()
            .map(|d| (Level::Hint, UNLAYERED, none, 0, d))
            .collect();
        matched.extend(inline.iter().map(|d| {
            let level = if d.important {
                Level::InlineImportant
            } else {
                Level::Inline
            };
            (level, UNLAYERED, none, 0, d)
        }));
        let candidates = element
            .id()
            .and_then(|id| self.by_id.get(id))
            .into_iter()
            .chain(element.classes().filter_map(|c| self.by_class.get(c)))
            .chain(self.by_tag.get(element.name.as_str()))
            .chain(Some(&self.other))
            .flatten();
        for candidate in candidates {
            if !matcher.matches(node, candidate.selector) || !contained(candidate.containers) {
                continue;
            }
            for declaration in candidate.declarations {
                let level = match (candidate.user_agent, declaration.important) {
                    (true, false) => Level::UserAgent,
                    (true, true) => Level::UserAgentImportant,
                    (false, false) => Level::Author,
                    (false, true) => Level::AuthorImportant,
                };
                // Layers rank the other way round for what is important.
                let layer = if declaration.important {
                    UNLAYERED - candidate.layer
                } else {
                    candidate.layer
                };
                matched.push((
                    level,
                    layer,
                    candidate.selector.specificity,
                    candidate.order,
                    declaration,
                ));
            }
        }
        // Stable, so declarations within one rule keep their order.
        matched.sort_by_key(|&(level, layer, specificity, order, _)| {
            (level, layer, specificity, order)
        });
        matched.into_iter().map(|m| m.4).collect()
    }
}

/// Whether every `@supports` around a rule holds.
fn supported(rule: &Rule) -> bool {
    let test = |asked: &Support| match asked {
        Support::Declaration(d) => supports(&d.name, &d.value),
        Support::Selector(parsed) => *parsed,
    };
    rule.supports
        .iter()
        .all(|condition| condition.evaluate(&test) == Some(true))
}

/// A length from an attribute, where a bare number means pixels.
fn attribute_length(value: &str) -> String {
    match value.trim().parse::<f32>() {
        Ok(pixels) => format!("{pixels}px"),
        Err(_) => value.trim().to_owned(),
    }
}

/// Old presentational attributes, which rank below every author rule.
/// `drawing` is true inside `<svg>`, where attributes paint the shapes.
fn hints(doc: &Document, node: NodeId, drawing: bool) -> Vec<Declaration> {
    let Some(element) = doc.element(node) else {
        return Vec::new();
    };
    let name = element.name.as_str();
    let mut css = String::new();
    let mut hint = |property: &str, value: Option<&str>| {
        if let Some(value) = value.filter(|v| !v.contains([';', '{', '}'])) {
            css.push_str(&format!("{property}:{value};"));
        }
    };
    let length = |attribute: &str| element.attr(attribute).map(attribute_length);
    hint("background-color", element.attr("bgcolor"));
    if matches!(name, "table" | "td" | "th" | "img" | "iframe" | "hr") {
        hint("width", length("width").as_deref());
        hint("height", length("height").as_deref());
    }
    if matches!(name, "tr" | "td" | "th" | "thead" | "tbody" | "tfoot") {
        hint("vertical-align", element.attr("valign"));
    }
    match name {
        "font" => hint("color", element.attr("color")),
        "body" => hint("color", element.attr("text")),
        "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            hint("text-align", element.attr("align"));
        }
        "div" | "td" | "th" | "tr" | "thead" | "tbody" | "tfoot" => {
            // These align the boxes inside them too.
            let align =
                element
                    .attr("align")
                    .map(|v| match v.trim().to_ascii_lowercase().as_str() {
                        "left" => "-webkit-left".to_owned(),
                        "center" | "middle" => "-webkit-center".to_owned(),
                        "right" => "-webkit-right".to_owned(),
                        other => other.to_owned(),
                    });
            hint("text-align", align.as_deref());
        }
        "img" => hint("float", element.attr("align")),
        "table" => match element.attr("align") {
            Some("center") => {
                hint("margin-left", Some("auto"));
                hint("margin-right", Some("auto"));
            }
            align => hint("float", align),
        },
        "br" => hint(
            "clear",
            element
                .attr("clear")
                .map(|v| if v == "all" { "both" } else { v }),
        ),
        _ => {}
    }
    if drawing {
        for attribute in svg::ATTRIBUTES {
            hint(attribute, element.attr(attribute));
        }
        for attribute in ["color", "display", "visibility"] {
            hint(attribute, element.attr(attribute));
        }
        if name == "svg" {
            hint("width", length("width").as_deref());
            hint("height", length("height").as_deref());
        }
    }
    if name == "table" {
        hint("border-spacing", length("cellspacing").as_deref());
        if let Some(width) = element
            .attr("border")
            .map(|b| b.trim().parse().unwrap_or(1.0_f32))
            .filter(|w| *w > 0.0)
        {
            hint("border-width", Some(&format!("{width}px")));
            hint("border-style", Some("solid"));
            hint("border-color", Some("#808080"));
        }
    }
    if matches!(name, "td" | "th") {
        if element.attr("nowrap").is_some() {
            hint("white-space", Some("nowrap"));
        }
        // Cell padding and borders are set on the table around them.
        let mut up = doc.parent(node);
        while let Some(parent) = up {
            if let Some(table) = doc.element(parent).filter(|e| e.name == "table") {
                hint(
                    "padding",
                    table.attr("cellpadding").map(attribute_length).as_deref(),
                );
                let bordered = table
                    .attr("border")
                    .is_some_and(|b| b.trim().parse::<f32>().map_or(true, |w| w > 0.0));
                if bordered {
                    hint("border", Some("1px solid #808080"));
                }
                break;
            }
            up = doc.parent(parent);
        }
    }
    if css.is_empty() {
        Vec::new()
    } else {
        parse_declarations(&css)
    }
}

/// Replaces `var()` references. `None` if a reference cannot be resolved.
fn substitute(
    value: &[Token],
    custom: &CustomProperties,
    depth: usize,
    out: &mut Vec<Token>,
) -> Option<()> {
    if depth > 16 {
        return None;
    }
    let mut i = 0;
    while i < value.len() {
        if out.len() > MAX_SUBSTITUTED {
            return None;
        }
        if !matches!(&value[i], Token::Function(f) if f == "var") {
            out.push(value[i].clone());
            i += 1;
            continue;
        }
        let mut open = 1;
        let mut end = i + 1;
        while end < value.len() && open > 0 {
            match value[end] {
                Token::Function(_) | Token::LeftParen => open += 1,
                Token::RightParen => open -= 1,
                _ => {}
            }
            end += 1;
        }
        let inner = &value[i + 1..end - usize::from(open == 0)];
        let comma = inner.iter().position(|t| *t == Token::Comma);
        let name = inner[..comma.unwrap_or(inner.len())]
            .iter()
            .find_map(|t| match t {
                Token::Ident(n) => Some(n),
                _ => None,
            })?;
        match (custom.get(name), comma) {
            (Some(found), _) => substitute(found, custom, depth + 1, out)?,
            (None, Some(comma)) => substitute(&inner[comma + 1..], custom, depth + 1, out)?,
            (None, None) => return None,
        }
        i = end;
    }
    Some(())
}

fn uses_var(value: &[Token]) -> bool {
    value
        .iter()
        .any(|t| matches!(t, Token::Function(f) if f == "var"))
}

fn compute(declarations: &[&Declaration], context: Context<'_>) -> ComputedStyle {
    let mut style = ComputedStyle::inherited(context.parent);

    // Custom properties first, since other values may refer to them. Only
    // ones that change something force a copy of the inherited map.
    let own: Vec<_> = declarations
        .iter()
        .filter(|d| d.name.starts_with("--") && style.custom.get(&d.name) != Some(&d.value))
        .collect();
    if !own.is_empty() {
        let mut custom = (*style.custom).clone();
        for d in own {
            custom.insert(d.name.clone(), d.value.clone());
        }
        style.custom = Arc::new(custom);
    }

    let mut longhands = Vec::new();
    for declaration in declarations.iter().filter(|d| !d.name.starts_with("--")) {
        if uses_var(&declaration.value) {
            let mut value = Vec::new();
            if substitute(&declaration.value, &style.custom, 0, &mut value).is_some() {
                longhands.extend(expand(&declaration.name, &value));
            }
        } else {
            longhands.extend(expand(&declaration.name, &declaration.value));
        }
    }
    // `em` lengths depend on the font size, and `currentColor` on the color,
    // so those two are settled before everything else.
    let early = |name: &str| matches!(name, "font-size" | "color");
    for (name, value) in longhands.iter().filter(|(n, _)| early(n)) {
        apply(&mut style, name, value, context);
    }
    for (name, value) in longhands.iter().filter(|(n, _)| !early(n)) {
        apply(&mut style, name, value, context);
    }
    // Scaled to nothing, a box cannot be seen or clicked.
    if style.transform.as_ref().is_some_and(|t| t.collapses()) {
        style.transparent = true;
    }
    // A box cannot be clipped on one axis and spill on the other.
    if style.clips() {
        for overflow in [&mut style.overflow_x, &mut style.overflow_y] {
            if *overflow == Overflow::Visible {
                *overflow = Overflow::Scroll;
            }
        }
    }
    // A box out of flow or floated is block level whatever it was.
    if style.out_of_flow() {
        style.float = Float::None;
    }
    if style.out_of_flow() || style.float != Float::None {
        style.blockify();
    }
    style
}

/// Elements that are nothing without their box, so `display: contents` hides
/// them.
fn needs_a_box(tag: &str) -> bool {
    matches!(
        tag,
        "br" | "wbr"
            | "img"
            | "svg"
            | "input"
            | "select"
            | "textarea"
            | "canvas"
            | "video"
            | "audio"
            | "iframe"
            | "embed"
            | "object"
            | "meter"
            | "progress"
    )
}

/// Computes the style of every rendered element. `author` sheets are in
/// document order.
pub fn style_document(doc: &Document, author: &[Stylesheet], media: &MediaContext) -> StyleTree {
    style_contained(doc, author, media, &ContainerSizes::new())
}

/// The width and height of the content box of each query container, as a
/// layout found them.
pub type ContainerSizes = HashMap<NodeId, (f32, f32)>;

/// Whether the queries around a rule pass. `first` is the nearest element that
/// could be the container asked.
fn queries_pass(
    queries: &[Arc<ContainerQuery>],
    first: Option<NodeId>,
    doc: &Document,
    styles: &[Option<Arc<ComputedStyle>>],
    sizes: &ContainerSizes,
    root_font_size: f32,
) -> bool {
    queries.iter().all(|query| {
        let answers = |node: NodeId| {
            let style = styles[node.index()].as_ref()?;
            let kind_will_do = match style.container_type {
                _ if !query.needs_size() => true,
                ContainerType::Size => true,
                ContainerType::InlineSize => !query.needs_height(),
                ContainerType::Normal => false,
            };
            let named = query.name.as_ref().is_none_or(|wanted| {
                let names = style.container_names.as_deref().unwrap_or_default();
                names.contains(wanted)
            });
            (kind_will_do && named).then_some((node, style.font_size))
        };
        let container = std::iter::successors(first, |&n| doc.parent(n)).find_map(answers);
        container.is_some_and(|(node, font_size)| {
            if !query.needs_size() {
                return true;
            }
            // Not yet laid out, or with no box to measure.
            sizes.get(&node).is_some_and(|&(width, height)| {
                query.matches(&ContainerSize {
                    width,
                    height,
                    font_size,
                    root_font_size,
                })
            })
        })
    })
}

/// [`style_document`], with the containers known to be of these sizes.
pub fn style_contained(
    doc: &Document,
    author: &[Stylesheet],
    media: &MediaContext,
    sizes: &ContainerSizes,
) -> StyleTree {
    let has_doctype = doc.children(doc.root()).iter().any(
        |&n| matches!(doc.data(n), NodeData::Doctype { name } if name.eq_ignore_ascii_case("html")),
    );
    let layers = Layers::new(author);
    let indexed = |part| {
        let mut index = RuleIndex {
            part,
            ..RuleIndex::default()
        };
        index.add(&USER_AGENT, true, media, &layers);
        if !has_doctype {
            index.add(&QUIRKS, true, media, &layers);
        }
        for sheet in author {
            index.add(sheet, false, media, &layers);
        }
        index
    };
    let index = indexed(None);
    let pseudo =
        [PseudoElement::Before, PseudoElement::After].map(|which| (which, indexed(Some(which))));

    let initial = ComputedStyle::initial();
    let mut rem = initial.font_size;
    let mut styles: Vec<Option<Arc<ComputedStyle>>> = vec![None; doc.len()];
    let mut generated = HashMap::new();
    // Which elements a closed `<details>` keeps out of sight.
    let mut folded_away = vec![false; doc.len()];
    // Which elements are `<svg>` or inside one.
    let mut drawing = vec![false; doc.len()];
    let matcher = Matcher::new(doc);
    // Document order visits parents before children.
    for node in doc.descendants(doc.root()) {
        let Some(element) = doc.element(node) else {
            continue;
        };
        if folded_away[node.index()] {
            continue;
        }
        let parent_node = doc.parent(node);
        let is_root = parent_node == Some(doc.root());
        let parent = match parent_node.and_then(|p| styles[p.index()].clone()) {
            Some(parent) => parent,
            None if is_root => Arc::new(initial.clone()),
            // Inside a `display: none` subtree.
            None => continue,
        };

        drawing[node.index()] =
            element.name == "svg" || parent_node.is_some_and(|p| drawing[p.index()]);
        let hints = hints(doc, node, drawing[node.index()]);
        let inline = element
            .attr("style")
            .map(parse_declarations)
            .unwrap_or_default();
        let asked = |first| {
            let styles = &styles;
            move |queries: &[Arc<ContainerQuery>]| {
                queries_pass(queries, first, doc, styles, sizes, rem)
            }
        };
        let ordered = index.cascade(&matcher, node, &hints, &inline, &asked(parent_node));

        let context = Context {
            parent: &parent,
            rem,
            viewport: (media.width, media.height),
        };
        let mut style = compute(&ordered, context);
        if style.display == Display::Contents {
            if is_root {
                style.display = Display::Block;
            } else if needs_a_box(&element.name) {
                continue;
            } else {
                // With no box, there is nothing for `opacity` to act on.
                style.transparent = parent.transparent;
            }
        }
        if is_root {
            rem = style.font_size;
        }
        if style.display == Display::None {
            continue;
        }
        if let Some(shown) = folded(doc, node) {
            for &child in doc.children(node) {
                folded_away[child.index()] = shown != Some(child);
            }
        }
        let style = Arc::new(style);
        // Stored first, as the element can be the container of its own parts.
        styles[node.index()] = Some(style.clone());
        for (which, index) in &pseudo {
            if index.count == 0 {
                continue;
            }
            let contained = |queries: &[Arc<ContainerQuery>]| {
                queries_pass(queries, Some(node), doc, &styles, sizes, rem)
            };
            let ordered = index.cascade(&matcher, node, &[], &[], &contained);
            if !ordered.iter().any(|d| d.name == "content") {
                continue;
            }
            let context = Context {
                parent: &style,
                ..context
            };
            let own = compute(&ordered, context);
            if own.display == Display::None {
                continue;
            }
            if let Some(text) = generated::content(&ordered, element, &own.custom) {
                let style = Arc::new(own);
                generated.insert((node, *which), Generated { style, text });
            }
        }
    }
    let asks_about_containers = author
        .iter()
        .any(|sheet| sheet.rules.iter().any(|r| !r.containers.is_empty()));
    StyleTree {
        asks_about_containers,
        styles,
        generated,
    }
}

#[cfg(test)]
mod tests;
