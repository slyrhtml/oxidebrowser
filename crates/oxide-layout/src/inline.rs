//! Inline formatting: white-space processing, line breaking and alignment.

use oxide_style::{ComputedStyle, TextAlign, TextTransform};

use crate::{
    Font, Line, Rect, TextRun,
    block::Context,
    boxes::{InlineItem, Span},
};

/// Where the baseline sits below the top of a line. Half of the extra leading
/// goes above the text; the ascent is taken as 0.8 of the font size.
pub(crate) fn baseline_offset(font_size: f32, line_height: f32) -> f32 {
    (line_height - font_size) / 2.0 + 0.8 * font_size
}

/// Text that cannot be split across lines.
struct Piece<'a> {
    text: String,
    span: &'a Span,
    width: f32,
}

struct Lines<'a> {
    strut: &'a ComputedStyle,
    x: f32,
    width: f32,
    y: f32,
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
        });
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
        });
        let space_width = space.as_ref().map_or(0.0, |s| s.width);
        // The tolerance keeps rounding from wrapping text that exactly fits.
        let overflows = self.used + space_width + word_width > self.width + 0.01;
        if wraps && overflows && !self.current.is_empty() {
            self.end_line(context);
        } else if let Some(space) = space {
            self.used += space.width;
            self.current.push(space);
        }
        self.used += word_width;
        self.current.append(&mut self.word);
    }

    /// Finishes the current line, even if it is empty.
    fn end_line(&mut self, context: &mut Context<'_, '_>) {
        // Join neighbouring pieces that came from the same element.
        let mut runs: Vec<(String, &Span, f32)> = Vec::new();
        for piece in std::mem::take(&mut self.current) {
            match runs.last_mut() {
                Some((text, span, width))
                    if std::ptr::eq(*span, piece.span) && !piece.text.is_empty() =>
                {
                    text.push_str(&piece.text);
                    *width += piece.width;
                }
                _ => runs.push((piece.text, piece.span, piece.width)),
            }
        }

        let strut_height = self.strut.line_height_px();
        let mut ascent = baseline_offset(self.strut.font_size, strut_height);
        let mut descent = strut_height - ascent;
        for (_, span, _) in &runs {
            let height = span.style.line_height_px();
            let offset = baseline_offset(span.style.font_size, height);
            ascent = ascent.max(offset);
            descent = descent.max(height - offset);
        }

        // Measure joined text so that positions match how it will be shaped.
        for (text, span, width) in &mut runs {
            if !text.is_empty() {
                *width = Self::measure(context, text, span);
            }
        }
        let line_width: f32 = runs.iter().map(|r| r.2).sum();
        let spare = (self.width - line_width).max(0.0);
        let mut x = self.x
            + match self.strut.text_align {
                TextAlign::Left => 0.0,
                TextAlign::Center => spare / 2.0,
                TextAlign::Right => spare,
            };
        let left = x;
        let baseline = self.y + ascent;
        let mut out = Vec::with_capacity(runs.len());
        for (text, span, width) in runs {
            // Gaps have width but no text.
            if !text.is_empty() {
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
                    link: span.link,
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
        layout(context, items, strut, 0.0, 0.0, width)
            .0
            .iter()
            .map(|line| line.rect.width)
            .fold(0.0, f32::max)
    };
    (widest(0.0), widest(1.0e7))
}

/// Returns the lines and their total height.
pub(crate) fn layout<'t>(
    context: &mut Context<'_, 't>,
    items: &'t [InlineItem],
    strut: &ComputedStyle,
    x: f32,
    y: f32,
    width: f32,
) -> (Vec<Line>, f32) {
    let mut lines = Lines {
        strut,
        x,
        width,
        y,
        done: Vec::new(),
        current: Vec::new(),
        used: 0.0,
        space: None,
        word: Vec::new(),
    };
    // Whether the next collapsible space would follow another, or start a line.
    let mut collapsing = true;
    let mut at_word_start = true;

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
            }),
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
