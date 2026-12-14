//! The computed style of one element.

use crate::svg::SvgStyle;
use crate::transform::Transform;
use std::sync::Arc;

use crate::{
    background::Background,
    grid::GridStyle,
    values::{Color, Length},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    None,
    /// No box of its own: the children take its place in the parent.
    Contents,
    Block,
    Inline,
    /// Placed in a line like a word, laid out inside like a block.
    InlineBlock,
    Flex,
    /// A flex container placed in a line.
    InlineFlex,
    Grid,
    InlineGrid,
    ListItem,
    Table,
    InlineTable,
    TableCaption,
    TableHeaderGroup,
    TableRowGroup,
    TableFooterGroup,
    TableRow,
    TableCell,
}

impl Display {
    /// Whether the box is placed in a line but laid out inside as a unit.
    pub fn is_atomic(self) -> bool {
        matches!(
            self,
            Self::InlineBlock | Self::InlineFlex | Self::InlineGrid | Self::InlineTable
        )
    }

    pub fn is_table(self) -> bool {
        matches!(self, Self::Table | Self::InlineTable)
    }

    /// Whether the box only holds rows or cells.
    pub fn is_table_structure(self) -> bool {
        matches!(
            self,
            Self::Table
                | Self::InlineTable
                | Self::TableHeaderGroup
                | Self::TableRowGroup
                | Self::TableFooterGroup
                | Self::TableRow
        )
    }

    pub fn is_flex(self) -> bool {
        matches!(self, Self::Flex | Self::InlineFlex)
    }

    pub fn is_grid(self) -> bool {
        matches!(self, Self::Grid | Self::InlineGrid)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexDirection {
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlexWrap {
    NoWrap,
    Wrap,
    WrapReverse,
}

/// How items or lines share space: `justify-content` and `align-content`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Distribution {
    /// `normal` and `stretch`.
    Normal,
    Start,
    End,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// Where an item sits across its line: `align-items` and `align-self`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// Also `normal`.
    Stretch,
    /// Also `baseline`, which is not computed.
    Start,
    End,
    Center,
}

/// The properties of a flex container and of the items in one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlexStyle {
    pub direction: FlexDirection,
    pub wrap: FlexWrap,
    pub justify_content: Distribution,
    pub align_content: Distribution,
    pub align_items: Align,
    /// `None` is `auto`.
    pub align_self: Option<Align>,
    pub grow: f32,
    pub shrink: f32,
    /// `None` is `auto`.
    pub basis: Option<Length>,
    pub order: i32,
    pub row_gap: Length,
    pub column_gap: Length,
}

impl Default for FlexStyle {
    fn default() -> Self {
        Self {
            direction: FlexDirection::Row,
            wrap: FlexWrap::NoWrap,
            justify_content: Distribution::Normal,
            align_content: Distribution::Normal,
            align_items: Align::Stretch,
            align_self: None,
            grow: 0.0,
            shrink: 1.0,
            basis: None,
            order: 0,
            row_gap: Length::ZERO,
            column_gap: Length::ZERO,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Float {
    None,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clear {
    None,
    Left,
    Right,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
    /// Laid out as static: it does not stick yet.
    Sticky,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overflow {
    Visible,
    Hidden,
    /// `scroll` and `auto`.
    Scroll,
}

/// `vertical-align`, which only table cells use so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerticalAlign {
    /// Also every value not listed here.
    Baseline,
    Top,
    Middle,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhiteSpace {
    Normal,
    NoWrap,
    Pre,
    PreWrap,
    PreLine,
}

impl WhiteSpace {
    pub fn collapses_spaces(self) -> bool {
        matches!(self, Self::Normal | Self::NoWrap | Self::PreLine)
    }

    pub fn keeps_newlines(self) -> bool {
        matches!(self, Self::Pre | Self::PreWrap | Self::PreLine)
    }

    pub fn wraps(self) -> bool {
        !matches!(self, Self::Pre | Self::NoWrap)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontFamily {
    Serif,
    SansSerif,
    Monospace,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineHeight {
    Normal,
    /// A multiple of the font size, inherited as the multiple.
    Factor(f32),
    Px(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListStyle {
    None,
    Disc,
    Circle,
    Square,
    Decimal,
    LowerAlpha,
    UpperAlpha,
    /// The triangle of a closed `<summary>`, and of an open one.
    DisclosureClosed,
    DisclosureOpen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextTransform {
    None,
    Uppercase,
    Lowercase,
    Capitalize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Decoration {
    pub underline: bool,
    pub line_through: bool,
}

/// Values for the four sides of a box.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Edges<T> {
    pub top: T,
    pub right: T,
    pub bottom: T,
    pub left: T,
}

impl<T: Copy> Edges<T> {
    pub fn all(value: T) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Border {
    pub width: f32,
    pub visible: bool,
    /// `None` means the element's text color.
    pub color: Option<Color>,
}

impl Default for Border {
    fn default() -> Self {
        Self {
            // `medium`
            width: 3.0,
            visible: false,
            color: None,
        }
    }
}

/// `container-type`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ContainerType {
    #[default]
    Normal,
    /// The width can be asked about.
    InlineSize,
    /// The width and the height can.
    Size,
}

/// Custom properties in effect on an element, shared with descendants that add
/// none of their own.
pub type CustomProperties = Arc<std::collections::HashMap<String, Vec<oxide_css::Token>>>;

#[derive(Debug, Clone, PartialEq)]
pub struct ComputedStyle {
    // Inherited.
    pub color: Color,
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub font_family: FontFamily,
    pub line_height: LineHeight,
    pub text_align: TextAlign,
    /// Whether `text_align` places child boxes as well as lines, as
    /// `<center>` and the `align` attribute do.
    pub align_blocks: bool,
    pub white_space: WhiteSpace,
    /// How far the first line of a block starts from its edge.
    pub text_indent: Length,
    pub visible: bool,
    pub list_style: ListStyle,
    pub text_transform: TextTransform,
    pub custom: CustomProperties,
    pub border_collapse: bool,
    /// Horizontal and vertical space between table cells.
    pub border_spacing: (f32, f32),
    /// This element's decoration together with its ancestors'.
    pub decoration: Decoration,

    // Not inherited.
    pub display: Display,
    pub background: Color,
    /// `None` until one of the background image properties is set.
    pub background_images: Option<Arc<Background>>,
    /// `None` is `auto`.
    pub margin: Edges<Option<Length>>,
    pub padding: Edges<Length>,
    pub border: Edges<Border>,
    pub border_radius: f32,
    pub width: Option<Length>,
    pub height: Option<Length>,
    pub min_width: Option<Length>,
    pub max_width: Option<Length>,
    pub min_height: Option<Length>,
    pub max_height: Option<Length>,
    pub border_box: bool,
    pub position: Position,
    /// `top`, `right`, `bottom` and `left`; `None` is `auto`.
    pub offsets: Edges<Option<Length>>,
    /// `None` is `auto`.
    pub z_index: Option<i32>,
    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    pub float: Float,
    pub clear: Clear,
    pub flex: FlexStyle,
    /// `None` until a grid property is set; see [`Self::grid`].
    pub grid: Option<Arc<GridStyle>>,
    /// Set by `mask-image`. Masks are not drawn, and painting the background
    /// uncut would show a solid block where an icon should be.
    pub masked: bool,
    /// Set by `appearance: none`: the page draws the control's decorations.
    pub plain: bool,
    /// `None` unless a transform property is set to something.
    pub transform: Option<Arc<Transform>>,
    /// What this element sets of the properties that paint SVG shapes.
    pub svg: Option<Arc<SvgStyle>>,
    pub vertical_align: VerticalAlign,
    /// True when `opacity` is zero. Partial opacity is not supported.
    pub transparent: bool,
    /// Whether `@container` can ask about the size of this box, which then
    /// does not depend on what is inside.
    pub container_type: ContainerType,
    /// The names `@container` can ask for it by.
    pub container_names: Option<Arc<[String]>>,
}

impl ComputedStyle {
    pub fn initial() -> Self {
        Self {
            color: Color::BLACK,
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            font_family: FontFamily::Serif,
            line_height: LineHeight::Normal,
            text_align: TextAlign::Left,
            align_blocks: false,
            white_space: WhiteSpace::Normal,
            text_indent: Length::ZERO,
            visible: true,
            list_style: ListStyle::Disc,
            text_transform: TextTransform::None,
            custom: CustomProperties::default(),
            decoration: Decoration::default(),
            display: Display::Inline,
            background: Color::TRANSPARENT,
            background_images: None,
            margin: Edges::all(Some(Length::ZERO)),
            padding: Edges::all(Length::ZERO),
            border: Edges::default(),
            border_radius: 0.0,
            width: None,
            height: None,
            min_width: None,
            max_width: None,
            min_height: None,
            max_height: None,
            border_box: false,
            position: Position::Static,
            offsets: Edges::all(None),
            z_index: None,
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            float: Float::None,
            clear: Clear::None,
            flex: FlexStyle::default(),
            grid: None,
            masked: false,
            plain: false,
            transform: None,
            svg: None,
            vertical_align: VerticalAlign::Baseline,
            border_collapse: false,
            border_spacing: (0.0, 0.0),
            transparent: false,
            container_type: ContainerType::Normal,
            container_names: None,
        }
    }

    /// The style a child starts from before any declaration applies.
    pub fn inherited(parent: &Self) -> Self {
        Self {
            color: parent.color,
            font_size: parent.font_size,
            font_weight: parent.font_weight,
            italic: parent.italic,
            font_family: parent.font_family,
            line_height: parent.line_height,
            text_align: parent.text_align,
            align_blocks: parent.align_blocks,
            white_space: parent.white_space,
            text_indent: parent.text_indent,
            visible: parent.visible,
            list_style: parent.list_style,
            text_transform: parent.text_transform,
            custom: parent.custom.clone(),
            border_collapse: parent.border_collapse,
            border_spacing: parent.border_spacing,
            decoration: parent.decoration,
            ..Self::initial()
        }
    }

    /// Makes an inline-level box block level.
    pub fn blockify(&mut self) {
        self.display = match self.display {
            Display::Inline | Display::InlineBlock => Display::Block,
            Display::InlineFlex => Display::Flex,
            Display::InlineGrid => Display::Grid,
            Display::InlineTable => Display::Table,
            Display::TableCaption
            | Display::TableHeaderGroup
            | Display::TableRowGroup
            | Display::TableFooterGroup
            | Display::TableRow
            | Display::TableCell => Display::Block,
            other => other,
        };
    }

    pub fn grid(&self) -> &GridStyle {
        self.grid.as_deref().unwrap_or(&crate::grid::INITIAL)
    }

    pub fn line_height_px(&self) -> f32 {
        match self.line_height {
            LineHeight::Normal => self.font_size * 1.2,
            LineHeight::Factor(f) => self.font_size * f,
            LineHeight::Px(px) => px,
        }
    }

    /// Whether the box is taken out of normal flow.
    pub fn out_of_flow(&self) -> bool {
        matches!(self.position, Position::Absolute | Position::Fixed)
    }

    /// Whether what is inside is laid out apart from what is around: floats do
    /// not cross its edges and margins do not collapse through them.
    pub fn establishes_context(&self) -> bool {
        self.out_of_flow()
            || self.clips()
            || self.container_type != ContainerType::Normal
            || self.float != Float::None
            || self.display.is_atomic()
            || self.display.is_flex()
            || self.display.is_grid()
            || matches!(
                self.display,
                Display::Table | Display::TableCell | Display::TableCaption
            )
    }

    /// Whether content outside the box is cut off.
    pub fn clips(&self) -> bool {
        self.overflow_x != Overflow::Visible || self.overflow_y != Overflow::Visible
    }

    pub fn border_width(&self) -> Edges<f32> {
        let used = |b: Border| if b.visible { b.width } else { 0.0 };
        Edges {
            top: used(self.border.top),
            right: used(self.border.right),
            bottom: used(self.border.bottom),
            left: used(self.border.left),
        }
    }
}
