//! Inline formatting: white-space processing, line breaking and alignment.

use oxide_style::{ComputedStyle, Float, TextAlign, TextTransform};

use crate::{
    BoxFragment, Content, Font, Line, Rect, TextRun,
    block::{Containing, Context},
    boxes::{InlineItem, Span},
    floats::Loose,
};

/// Where the baseline sits below the top of a line. Half of the extra leading
/// goes above the text; the ascent is taken as 0.8 of the font size.
pub(crate) fn baseline_offset(font_size: f32, line_height: f32) -> f32 {
    (line_height - font_size) / 2.0 + 0.8 * font_size
}

/// Text or a box that cannot be split across lines.
struct Piece<'a> {
    text: String,
    span: &'a Span,
    width: f32,
    atom: Option<Atom>,
    /// The text caret goes here.
    caret: bool,
}

/// An `inline-block` on its way into a line.
struct Atom {
    loose: Loose,
    /// From the top of its margin box to its baseline.
    ascent: f32,
    height: f32,
}

/// The baseline of the last line of text in a box.
fn last_baseline(fragment: &BoxFragment) -> Option<f32> {
    match &fragment.content {
        Content::Replaced => None,
        Content::Boxes(children) => children.iter().rev().find_map(last_baseline),
        Content::Lines(lines) => lines
            .iter()
            .rev()
            .find_map(|line| line.runs.first().map(|r| r.baseline)),
    }
}

struct Lines<'a> {
    strut: &'a ComputedStyle,
    x: f32,
    width: f32,
    y: f32,
    /// Extra space before the text of the first line, possibly negative.
    indent: f32,
    done: Vec<Line>,
    /// Pieces on the current line.
    current: Vec<Piece<'a>>,
    used: f32,
    /// A collapsible space that is placed only if more follows on this line.
    space: Option<&'a Span>,
    /// Pieces since the last break opportunity.
    word: Vec<Piece<'a>>,
}

impl<'a> Lines<'a> {
    fn measure(context: &mut Context<'_, '_>, text: &str, span: &Span) -> f32 {
        context.measurer.width(text, Font::of(&span.style))
    }

    fn push_word(&mut self, context: &mut Context<'_, '_>, text: &str, span: &'a Span) {
        let width = Self::measure(context, text, span);
        self.word.push(Piece {
            text: text.to_owned(),
            span,
            width,
            atom: None,
            caret: false,
        });
    }

    /// Where the current line starts and how wide it may be, beside floats.
    fn room(&self, context: &Context<'_, '_>) -> (f32, f32) {
        let (start, width) = match context.floats.last() {
            Some(floats) if !context.measuring => floats.range(
                self.y,
                self.strut.line_height_px(),
                self.x,
                self.x + self.width,
            ),
            _ => (self.x, self.width),
        };
        let indent = if self.done.is_empty() {
            self.indent
        } else {
            0.0
        };
        (start + indent, width - indent)
    }

    /// Adds the buffered characters to the pending word and empties the buffer.
    fn take(&mut self, context: &mut Context<'_, '_>, buffer: &mut String, span: &'a Span) {
        if !buffer.is_empty() {
            self.push_word(context, buffer, span);
            buffer.clear();
        }
    }

    /// Moves the pending word onto a line, breaking first if it does not fit.
    fn end_word(&mut self, context: &mut Context<'_, '_>) {
        let Some(first) = self.word.first() else {
            return;
        };
        let wraps = first.span.style.white_space.wraps();
        let word_width: f32 = self.word.iter().map(|p| p.width).sum();
        let space = self.space.take().map(|span| Piece {
            text: " ".to_owned(),
            span,
            width: Self::measure(context, " ", span),
            atom: None,
            caret: false,
        });
        let space_width = space.as_ref().map_or(0.0, |s| s.width);
        // The tolerance keeps rounding from wrapping text that exactly fits.
        let overflows = self.used + space_width + word_width > self.room(context).1 + 0.01;
        if wraps && overflows && !self.current.is_empty() {
            self.end_line(context);
        } else if let Some(space) = space {
            self.used += space.width;
            self.current.push(space);
        }
        // A line beside floats that cannot take even one word moves down.
        while self.current.is_empty()
            && !context.measuring
            && word_width > self.room(context).1 + 0.01
            && let Some(next) = context.floats.last().and_then(|f| f.next_edge(self.y))
        {
            self.y = next;
        }
        self.used += word_width;
        self.current.append(&mut self.word);
    }

    /// Finishes the current line, even if it is empty.
    fn end_line(&mut self, context: &mut Context<'_, '_>) {
        // Join neighbouring pieces that came from the same element.
        let mut runs: Vec<Piece<'a>> = Vec::new();
        for piece in std::mem::take(&mut self.current) {
            match runs.last_mut() {
                Some(run)
                    if std::ptr::eq(run.span, piece.span)
                        && !piece.text.is_empty()
                        && !piece.caret
                        && !run.caret
                        && run.atom.is_none() =>
                {
                    run.text.push_str(&piece.text);
                    run.width += piece.width;
                }
                _ => runs.push(piece),
            }
        }

        let strut_height = self.strut.line_height_px();
        let mut ascent = baseline_offset(self.strut.font_size, strut_height);
        let mut descent = strut_height - ascent;
        for run in &runs {
            let (above, height) = match &run.atom {
                Some(atom) => (atom.ascent, atom.height),
                None => {
                    let height = run.span.style.line_height_px();
                    (baseline_offset(run.span.style.font_size, height), height)
                }
            };
            ascent = ascent.max(above);
            descent = descent.max(height - above);
        }

        // Measure joined text so that positions match how it will be shaped.
        for run in &mut runs {
            if !run.text.is_empty() {
                run.width = Self::measure(context, &run.text, run.span);
            }
        }
        let line_width: f32 = runs.iter().map(|r| r.width).sum();
        let (start, room) = self.room(context);
        let spare = (room - line_width).max(0.0);
        let mut x = start
            + match self.strut.text_align {
                TextAlign::Left => 0.0,
                TextAlign::Center => spare / 2.0,
                TextAlign::Right => spare,
            };
        let left = x;
        let baseline = self.y + ascent;
        let mut out = Vec::with_capacity(runs.len());
        let mut boxes = Vec::new();
        let mut caret_at = None;
        for Piece {
            text,
            span,
            width,
            atom,
            caret,
        } in runs
        {
            if caret {
                caret_at = Some(x);
            }
            if let Some(atom) = atom {
                boxes.push(context.settle(atom.loose, x, baseline - atom.ascent));
            } else if !text.is_empty() {
                // Gaps have width but no text.
                out.push(TextRun {
                    x,
                    baseline,
                    width,
                    text,
                    font: Font::of(&span.style),
                    color: span.style.color,
                    decoration: span.style.decoration,
                    background: span.background,
                    visible: span.style.visible && !span.style.transparent,
                    target: span.target,
                });
            }
            x += width;
        }
        self.done.push(Line {
            rect: Rect {
                x: left,
                y: self.y,
                width: line_width,
                height: ascent + descent,
            },
            runs: out,
            boxes,
            caret: caret_at,
        });
        self.y += ascent + descent;
        self.used = 0.0;
        self.space = None;
    }
}

/// Ideographs and kana can break between any two characters.
fn breaks_anywhere(c: char) -> bool {
    matches!(c, '\u{2E80}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}')
}

fn transform(text: &str, how: TextTransform, at_word_start: &mut bool) -> String {
    match how {
        TextTransform::None => text.to_owned(),
        TextTransform::Uppercase => text.to_uppercase(),
        TextTransform::Lowercase => text.to_lowercase(),
        TextTransform::Capitalize => text
            .chars()
            .flat_map(|c| {
                let start = std::mem::replace(at_word_start, c.is_whitespace());
                if start {
                    c.to_uppercase().collect::<Vec<_>>()
                } else {
                    vec![c]
                }
            })
            .collect(),
    }
}

/// The narrowest the content can be made, and how wide it is unwrapped.
pub(crate) fn widths<'t>(
    context: &mut Context<'_, 't>,
    items: &'t [InlineItem],
    strut: &ComputedStyle,
) -> (f32, f32) {
    let mut widest = |width: f32| {
        let area = Rect {
            width,
            ..Rect::default()
        };
        let containing = Containing {
            width,
            height: None,
        };
        // A percentage indent is of a width not yet known.
        let indent = strut.text_indent.resolve(0.0);
        layout(context, items, strut, area, containing, &mut Vec::new())
            .0
            .iter()
            .enumerate()
            .map(|(i, line)| line.rect.width + if i == 0 { indent } else { 0.0 })
            .fold(0.0, f32::max)
    };
    let (mut narrowest, mut widest) = (widest(0.0), widest(1.0e7));
    for item in items {
        match item {
            InlineItem::Float(node) => {
                let (min, max) = context.outer_widths(node);
                narrowest = narrowest.max(min);
                widest += max;
            }
            InlineItem::Room(text, span) => {
                let width = context.measurer.width(text, Font::of(&span.style));
                narrowest = narrowest.max(width);
                widest = widest.max(width);
            }
            _ => {}
        }
    }
    (narrowest, widest)
}

/// Lines out `items` from the top left of `area`, adding any floats found to
/// `floats`. Returns the lines and their total height.
pub(crate) fn layout<'t>(
    context: &mut Context<'_, 't>,
    items: &'t [InlineItem],
    strut: &ComputedStyle,
    area: Rect,
    containing: Containing,
    floats: &mut Vec<BoxFragment>,
) -> (Vec<Line>, f32) {
    let Rect { x, y, width, .. } = area;
    let mut lines = Lines {
        strut,
        x,
        width,
        y,
        indent: strut.text_indent.resolve(if context.measuring {
            0.0
        } else {
            containing.width
        }),
        done: Vec::new(),
        current: Vec::new(),
        used: 0.0,
        space: None,
        word: Vec::new(),
    };
    // Whether the next collapsible space would follow another, or start a line.
    let mut collapsing = true;
    let mut at_word_start = true;
    // A caret has no style of its own; it borrows from the text around it.
    let caret_span = items.iter().find_map(|item| match item {
        InlineItem::Text(_, span) => Some(span),
        _ => None,
    });

    for item in items {
        match item {
            InlineItem::Anchor(node) => context.anchor(*node, lines.y),
            InlineItem::OutOfFlow(positioned) => {
                let pending: f32 = lines.word.iter().map(|p| p.width).sum();
                context.defer(positioned, lines.x + lines.used + pending, lines.y);
            }
            InlineItem::Gap(gap, span) => lines.word.push(Piece {
                text: String::new(),
                span,
                width: *gap,
                atom: None,
                caret: false,
            }),
            InlineItem::Caret => {
                // It takes its place in a word without splitting it.
                if let Some(span) = caret_span {
                    lines.word.push(Piece {
                        text: String::new(),
                        span,
                        width: 0.0,
                        atom: None,
                        caret: true,
                    });
                }
            }
            // Measured apart, in `widths`.
            InlineItem::Room(..) => {}
            InlineItem::Float(_) if context.measuring => {}
            InlineItem::Float(node) => {
                let pending: f32 = lines.word.iter().map(|p| p.width).sum();
                let loose = context.loose(node, containing);
                let size = loose.outer();
                // It goes beside this line if it fits, and below if not.
                let fits = lines.current.is_empty()
                    || lines.used + pending + size.0 <= lines.room(context).1;
                let top = if fits {
                    lines.y
                } else {
                    lines.y + strut.line_height_px()
                };
                debug_assert!(node.style.float != Float::None);
                floats.push(context.place_float(loose, node, lines.x, top, containing));
            }
            InlineItem::Atomic(node, span) => {
                lines.end_word(context);
                if std::mem::take(&mut collapsing) {
                    lines.space = lines.space.take().filter(|_| !lines.current.is_empty());
                }
                let (width, atom) = if context.measuring {
                    let (narrowest, widest) = context.outer_widths(node);
                    let width = if lines.width < 1.0 { narrowest } else { widest };
                    (width, None)
                } else {
                    let loose = context.loose(node, containing);
                    let size = loose.outer();
                    // Its baseline is its last line's, if it has one in view.
                    let ascent = last_baseline(&loose.fragment)
                        .filter(|_| !loose.fragment.style.clips())
                        .map_or(size.1, |b| loose.margin[0] + b - loose.fragment.rect.y);
                    let atom = Atom {
                        loose,
                        ascent,
                        height: size.1,
                    };
                    (size.0, Some(atom))
                };
                lines.word.push(Piece {
                    text: String::new(),
                    span,
                    width,
                    atom,
                    caret: false,
                });
                lines.end_word(context);
            }
            InlineItem::Break => {
                lines.end_word(context);
                lines.end_line(context);
                collapsing = true;
            }
            InlineItem::Text(text, span) => {
                let white_space = span.style.white_space;
                let text = transform(text, span.style.text_transform, &mut at_word_start);
                let mut buffer = String::new();
                let mut chars = text.chars().peekable();
                while let Some(c) = chars.next() {
                    if c == '\n' && white_space.keeps_newlines() {
                        lines.take(context, &mut buffer, span);
                        lines.end_word(context);
                        lines.end_line(context);
                        collapsing = true;
                    } else if c.is_ascii_whitespace() && white_space.collapses_spaces() {
                        lines.take(context, &mut buffer, span);
                        lines.end_word(context);
                        if !collapsing {
                            lines.space = Some(span);
                        }
                        collapsing = true;
                    } else {
                        collapsing = false;
                        match c {
                            '\t' => buffer.push_str("        "),
                            '\r' => {}
                            _ => buffer.push(c),
                        }
                        // Break opportunities inside a run of non-spaces.
                        let preserved_space = c == ' ' && chars.peek() != Some(&' ');
                        let hyphen = c == '-' && chars.peek().is_some_and(|n| n.is_alphabetic());
                        if white_space.wraps() && (preserved_space || hyphen || breaks_anywhere(c))
                        {
                            lines.take(context, &mut buffer, span);
                            lines.end_word(context);
                        }
                    }
                }
                lines.take(context, &mut buffer, span);
            }
        }
    }
    lines.end_word(context);
    if !lines.current.is_empty() {
        lines.end_line(context);
    }
    let height = lines.y - y;
    (lines.done, height)
}
