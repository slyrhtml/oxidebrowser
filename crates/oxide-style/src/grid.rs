//! Grid properties: what they compute to, and how they are parsed.
//!
//! Lines can be named with `[name]`, though not inside `repeat(auto-fill)` or
//! `auto-fit`. Subgrid is not supported.

use std::sync::Arc;

use oxide_css::Token;

use crate::{
    computed::Align,
    values::{Length, Units, components, keyword, length},
};

/// Most tracks a template can have, and the highest line an item can name.
pub const MAX_TRACKS: usize = 1000;
/// Most line names one template keeps.
const MAX_NAMES: usize = 4000;

/// One side of a track's size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Breadth {
    Length(Length),
    /// A share of the free space.
    Fr(f32),
    Auto,
    MinContent,
    MaxContent,
    /// `fit-content()`: as wide as the content, up to a limit.
    FitContent(Length),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Track {
    pub min: Breadth,
    pub max: Breadth,
}

impl Track {
    pub const AUTO: Track = Track {
        min: Breadth::Auto,
        max: Breadth::Auto,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatKind {
    Fill,
    /// Tracks left empty are removed.
    Fit,
}

/// `repeat(auto-fill, ...)`, whose count depends on the space available.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoRepeat {
    /// How many of the other tracks come before it.
    pub at: usize,
    pub kind: RepeatKind,
    pub tracks: Vec<Track>,
}

/// A `[name]` given to a line of a template.
#[derive(Debug, Clone, PartialEq)]
pub struct LineName {
    pub name: Arc<str>,
    /// The line, counting from zero among `Template::tracks`.
    pub line: usize,
    /// Whether it follows the automatic repetition, whose tracks then come
    /// before it as well.
    pub after_repeat: bool,
}

/// A `grid-template-columns` or `-rows` list.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Template {
    pub tracks: Vec<Track>,
    pub repeat: Option<AutoRepeat>,
    pub names: Vec<LineName>,
}

impl Template {
    fn name_line(&mut self, names: &[Token]) {
        for token in names {
            if let Token::Ident(name) = token
                && self.names.len() < MAX_NAMES
            {
                self.names.push(LineName {
                    name: name.as_str().into(),
                    line: self.tracks.len(),
                    after_repeat: self.repeat.is_some(),
                });
            }
        }
    }
}

/// A rectangle named by `grid-template-areas`, as line indices from zero.
#[derive(Debug, Clone, PartialEq)]
pub struct Area {
    pub name: String,
    pub rows: (usize, usize),
    pub columns: (usize, usize),
}

/// One end of an item's placement.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum GridLine {
    #[default]
    Auto,
    /// Counted from 1, or from the end if negative.
    Number(i32),
    Span(usize),
    /// An area's edge.
    Name(Arc<str>),
}

/// The grid properties of a container and of an item. Alignment along the
/// block axis and the gaps are shared with flexbox.
#[derive(Debug, Clone, PartialEq)]
pub struct GridStyle {
    pub columns: Template,
    pub rows: Template,
    pub auto_columns: Vec<Track>,
    pub auto_rows: Vec<Track>,
    pub areas: Vec<Area>,
    pub column_start: GridLine,
    pub column_end: GridLine,
    pub row_start: GridLine,
    pub row_end: GridLine,
    /// Items fill columns first.
    pub flow_column: bool,
    /// Later items may fill earlier holes.
    pub dense: bool,
    pub justify_items: Align,
    /// `None` is `auto`.
    pub justify_self: Option<Align>,
}

/// What every box that says nothing about grids has.
pub(crate) static INITIAL: GridStyle = GridStyle {
    columns: Template {
        tracks: Vec::new(),
        repeat: None,
        names: Vec::new(),
    },
    rows: Template {
        tracks: Vec::new(),
        repeat: None,
        names: Vec::new(),
    },
    auto_columns: Vec::new(),
    auto_rows: Vec::new(),
    areas: Vec::new(),
    column_start: GridLine::Auto,
    column_end: GridLine::Auto,
    row_start: GridLine::Auto,
    row_end: GridLine::Auto,
    flow_column: false,
    dense: false,
    justify_items: Align::Stretch,
    justify_self: None,
};

/// The arguments of a function, split at its top-level commas.
fn arguments(inner: &[Token]) -> Vec<&[Token]> {
    let mut depth = 0usize;
    let mut start = 0;
    let mut out = Vec::new();
    for (i, token) in inner.iter().enumerate() {
        match token {
            Token::Function(_) | Token::LeftParen => depth += 1,
            Token::RightParen => depth = depth.saturating_sub(1),
            Token::Comma if depth == 0 => {
                out.push(trim(&inner[start..i]));
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(trim(&inner[start..]));
    out
}

fn trim(mut tokens: &[Token]) -> &[Token] {
    while let [Token::Whitespace, rest @ ..] = tokens {
        tokens = rest;
    }
    while let [rest @ .., Token::Whitespace] = tokens {
        tokens = rest;
    }
    tokens
}

/// The tokens without any `[line names]`.
fn unnamed(tokens: &[Token]) -> Vec<Token> {
    let mut inside = false;
    let mut out = Vec::with_capacity(tokens.len());
    for token in tokens {
        match token {
            Token::LeftBracket => inside = true,
            Token::RightBracket => {
                inside = false;
                out.push(Token::Whitespace);
            }
            _ if !inside => out.push(token.clone()),
            _ => {}
        }
    }
    out
}

fn breadth(part: &[Token], units: Units) -> Option<Breadth> {
    Some(match part {
        [Token::Dimension(n, unit)] if unit.eq_ignore_ascii_case("fr") => {
            Breadth::Fr((*n >= 0.0).then_some(*n)?)
        }
        _ => match keyword(part).as_deref() {
            Some("auto") => Breadth::Auto,
            Some("min-content") => Breadth::MinContent,
            Some("max-content") => Breadth::MaxContent,
            _ => Breadth::Length(length(part, units)?),
        },
    })
}

fn track(part: &[Token], units: Units) -> Option<Track> {
    if let [Token::Function(name), inner @ .., Token::RightParen] = part {
        match (name.to_ascii_lowercase().as_str(), &arguments(inner)[..]) {
            ("minmax", &[min, max]) => {
                let min = match breadth(min, units)? {
                    Breadth::Fr(_) => Breadth::Auto,
                    min => min,
                };
                return Some(Track {
                    min,
                    max: breadth(max, units)?,
                });
            }
            ("fit-content", &[limit]) => {
                return Some(Track {
                    min: Breadth::Auto,
                    max: Breadth::FitContent(length(limit, units)?),
                });
            }
            // Perhaps `calc()` or one of its relatives.
            _ => {}
        }
    }
    Some(match breadth(part, units)? {
        Breadth::Fr(share) => Track {
            min: Breadth::Auto,
            max: Breadth::Fr(share),
        },
        one => Track { min: one, max: one },
    })
}

/// One piece of a track list.
enum Segment<'a> {
    /// The inside of a `[...]`.
    Names(&'a [Token]),
    Part(&'a [Token]),
}

/// Splits a track list into line names and the values between them.
fn segments(mut value: &[Token]) -> Vec<Segment<'_>> {
    let mut out = Vec::new();
    loop {
        // Brackets inside a function are left to whoever reads its arguments.
        let mut depth = 0usize;
        let open = value.iter().position(|token| {
            match token {
                Token::Function(_) | Token::LeftParen => depth += 1,
                Token::RightParen => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth == 0 && *token == Token::LeftBracket
        });
        let Some(open) = open else {
            out.extend(components(value).into_iter().map(Segment::Part));
            return out;
        };
        out.extend(components(&value[..open]).into_iter().map(Segment::Part));
        let inside = &value[open + 1..];
        let close = inside.iter().position(|t| *t == Token::RightBracket);
        out.push(Segment::Names(&inside[..close.unwrap_or(inside.len())]));
        value = close.map_or(&[][..], |close| &inside[close + 1..]);
    }
}

/// A list of tracks, with any `repeat()`s.
pub(crate) fn template(value: &[Token], units: Units) -> Option<Template> {
    if keyword(value).as_deref() == Some("none") {
        return Some(Template::default());
    }
    let mut out = Template::default();
    for segment in segments(value) {
        let part = match segment {
            Segment::Names(names) => {
                out.name_line(names);
                continue;
            }
            Segment::Part(part) => part,
        };
        match part {
            [Token::Function(name), inner @ .., Token::RightParen]
                if name.eq_ignore_ascii_case("repeat") =>
            {
                let [count, list] = arguments(inner)[..] else {
                    return None;
                };
                let list = segments(list);
                let tracks = list
                    .iter()
                    .filter_map(|segment| match segment {
                        Segment::Part(part) => Some(track(part, units)),
                        Segment::Names(_) => None,
                    })
                    .collect::<Option<Vec<_>>>()?;
                if tracks.is_empty() || tracks.len() > MAX_TRACKS {
                    return None;
                }
                let kind = match keyword(count).as_deref() {
                    Some("auto-fill") => Some(RepeatKind::Fill),
                    Some("auto-fit") => Some(RepeatKind::Fit),
                    _ => None,
                };
                if let Some(kind) = kind {
                    if out.repeat.is_some() {
                        return None;
                    }
                    out.repeat = Some(AutoRepeat {
                        at: out.tracks.len(),
                        kind,
                        tracks,
                    });
                    continue;
                }
                let [Token::Number(n)] = count else {
                    return None;
                };
                if *n < 1.0 || n.fract() != 0.0 {
                    return None;
                }
                let room = MAX_TRACKS - out.tracks.len().min(MAX_TRACKS);
                let times = (*n as usize).min(room / tracks.len());
                for _ in 0..times {
                    let mut next = tracks.iter();
                    for segment in &list {
                        match segment {
                            Segment::Names(names) => out.name_line(names),
                            Segment::Part(_) => out.tracks.extend(next.next()),
                        }
                    }
                }
            }
            part => out.tracks.push(track(part, units)?),
        }
        if out.tracks.len() > MAX_TRACKS {
            return None;
        }
    }
    Some(out)
}

/// The rows of `grid-template-areas`, one string each.
pub(crate) fn areas(value: &[Token]) -> Option<Vec<Area>> {
    if keyword(value).as_deref() == Some("none") {
        return Some(Vec::new());
    }
    let mut rows = Vec::new();
    for token in value {
        match token {
            Token::String(row) => rows.push(row.split_ascii_whitespace().collect::<Vec<_>>()),
            Token::Whitespace => {}
            _ => return None,
        }
    }
    named_areas(&rows)
}

fn named_areas(rows: &[Vec<&str>]) -> Option<Vec<Area>> {
    let width = rows.first()?.len();
    if width == 0 || width > 100 || rows.len() > 100 || rows.iter().any(|r| r.len() != width) {
        return None;
    }
    let mut found: Vec<Area> = Vec::new();
    for (row, cells) in rows.iter().enumerate() {
        for (column, &name) in cells.iter().enumerate() {
            if name.chars().all(|c| c == '.') {
                continue;
            }
            match found.iter_mut().find(|a| a.name == name) {
                Some(area) => {
                    area.rows.1 = area.rows.1.max(row + 1);
                    area.columns.0 = area.columns.0.min(column);
                    area.columns.1 = area.columns.1.max(column + 1);
                }
                None => found.push(Area {
                    name: name.to_owned(),
                    rows: (row, row + 1),
                    columns: (column, column + 1),
                }),
            }
        }
    }
    // Every area must be a filled rectangle.
    let solid = found.iter().all(|a| {
        (a.rows.0..a.rows.1)
            .all(|r| (a.columns.0..a.columns.1).all(|c| rows[r][c] == a.name.as_str()))
    });
    solid.then_some(found)
}

fn line(value: &[Token]) -> Option<GridLine> {
    let parts = components(value);
    let count = |n: f32| (n.fract() == 0.0).then(|| (n as i32).clamp(-1000, 1000));
    Some(match parts[..] {
        [[Token::Ident(word)]] => match word.to_ascii_lowercase().as_str() {
            "auto" => GridLine::Auto,
            // `span` alone is not a name.
            "span" => return None,
            _ => GridLine::Name(word.as_str().into()),
        },
        [[Token::Number(n)]] => match count(*n)? {
            0 => return None,
            n => GridLine::Number(n),
        },
        [[Token::Ident(span)], [Token::Number(n)]] | [[Token::Number(n)], [Token::Ident(span)]]
            if span.eq_ignore_ascii_case("span") =>
        {
            GridLine::Span(usize::try_from(count(*n)?).ok().filter(|&n| n > 0)?)
        }
        _ => return None,
    })
}

/// The longhands of `grid-column`, `grid-row` and `grid-area`: values divided
/// by slashes, where a missing one repeats a name and is otherwise `auto`.
pub(crate) fn lines_shorthand(name: &str, value: &[Token]) -> Vec<(String, Vec<Token>)> {
    let given: Vec<&[Token]> = value.split(|t| *t == Token::Delim('/')).map(trim).collect();
    let auto = vec![Token::Ident("auto".to_owned())];
    let is_name = |part: &[Token]| {
        matches!(part, [Token::Ident(w)]
            if !w.eq_ignore_ascii_case("auto") && !w.eq_ignore_ascii_case("span"))
    };
    let repeated = |from: &[Token]| {
        if is_name(from) {
            from.to_vec()
        } else {
            auto.clone()
        }
    };
    let at = |i: usize, else_from: &[Token]| {
        given
            .get(i)
            .map_or_else(|| repeated(else_from), |part| part.to_vec())
    };
    let long = |property: &str, value: Vec<Token>| (property.to_owned(), value);
    match name {
        "grid-column" | "grid-row" => {
            let start = at(0, &[]);
            let end = at(1, &start);
            vec![
                long(&format!("{name}-start"), start),
                long(&format!("{name}-end"), end),
            ]
        }
        _ => {
            let row_start = at(0, &[]);
            let column_start = at(1, &row_start);
            let row_end = at(2, &row_start);
            let column_end = at(3, &column_start);
            vec![
                long("grid-row-start", row_start),
                long("grid-column-start", column_start),
                long("grid-row-end", row_end),
                long("grid-column-end", column_end),
            ]
        }
    }
}

/// `grid-template: rows / columns`, where the rows may be area strings each
/// followed by its size.
pub(crate) fn template_shorthand(value: &[Token]) -> Vec<(String, Vec<Token>)> {
    let ident = |w: &str| vec![Token::Ident(w.to_owned())];
    let long = |property: &str, value: Vec<Token>| (property.to_owned(), value);
    let mut halves = value.splitn(2, |t| *t == Token::Delim('/')).map(trim);
    let rows = halves.next().unwrap_or_default();
    let columns = halves
        .next()
        .map_or_else(|| ident("none"), <[Token]>::to_vec);
    if !rows.iter().any(|t| matches!(t, Token::String(_))) {
        let rows = if rows.is_empty() {
            ident("none")
        } else {
            rows.to_vec()
        };
        return vec![
            long("grid-template-rows", rows),
            long("grid-template-columns", columns),
            long("grid-template-areas", ident("none")),
        ];
    }
    let mut strings = Vec::new();
    let mut sizes: Vec<Vec<Token>> = Vec::new();
    let rows = unnamed(rows);
    for part in components(&rows) {
        match part {
            [Token::String(_)] => {
                strings.extend_from_slice(part);
                sizes.push(ident("auto"));
            }
            size => {
                if let Some(last) = sizes.last_mut() {
                    *last = size.to_vec();
                }
            }
        }
    }
    vec![
        long("grid-template-rows", sizes.join(&Token::Whitespace)),
        long("grid-template-columns", columns),
        long("grid-template-areas", strings),
    ]
}

/// Applies one grid longhand. Returns `None`, changing nothing, if the value is
/// not understood.
pub(crate) fn set(
    grid: &mut GridStyle,
    name: &str,
    value: &[Token],
    units: Units,
    alignment: impl Fn(&str) -> Option<Align>,
) -> Option<()> {
    let auto_tracks = || {
        let list = template(value, units)?;
        list.repeat.is_none().then_some(list.tracks)
    };
    let last = || keyword(components(value).last()?);
    match name {
        "grid-template-columns" => grid.columns = template(value, units)?,
        "grid-template-rows" => grid.rows = template(value, units)?,
        "grid-template-areas" => grid.areas = areas(value)?,
        "grid-auto-columns" => grid.auto_columns = auto_tracks()?,
        "grid-auto-rows" => grid.auto_rows = auto_tracks()?,
        "grid-column-start" => grid.column_start = line(value)?,
        "grid-column-end" => grid.column_end = line(value)?,
        "grid-row-start" => grid.row_start = line(value)?,
        "grid-row-end" => grid.row_end = line(value)?,
        "grid-auto-flow" => {
            let words = components(value)
                .into_iter()
                .map(keyword)
                .collect::<Option<Vec<_>>>()?;
            let known = |w: &String| matches!(w.as_str(), "row" | "column" | "dense");
            if words.is_empty() || !words.iter().all(known) {
                return None;
            }
            grid.flow_column = words.iter().any(|w| w == "column");
            grid.dense = words.iter().any(|w| w == "dense");
        }
        "justify-items" => grid.justify_items = alignment(&last()?)?,
        "justify-self" => {
            grid.justify_self = match keyword(value).as_deref() {
                Some("auto") => None,
                _ => Some(alignment(&last()?)?),
            }
        }
        _ => return None,
    }
    Some(())
}

/// Copies one grid longhand, for `inherit`, `initial` and `unset`.
pub(crate) fn copy(name: &str, from: &GridStyle, to: &mut GridStyle) {
    match name {
        "grid-template-columns" => to.columns = from.columns.clone(),
        "grid-template-rows" => to.rows = from.rows.clone(),
        "grid-template-areas" => to.areas = from.areas.clone(),
        "grid-auto-columns" => to.auto_columns = from.auto_columns.clone(),
        "grid-auto-rows" => to.auto_rows = from.auto_rows.clone(),
        "grid-column-start" => to.column_start = from.column_start.clone(),
        "grid-column-end" => to.column_end = from.column_end.clone(),
        "grid-row-start" => to.row_start = from.row_start.clone(),
        "grid-row-end" => to.row_end = from.row_end.clone(),
        "grid-auto-flow" => (to.flow_column, to.dense) = (from.flow_column, from.dense),
        "justify-items" => to.justify_items = from.justify_items,
        "justify-self" => to.justify_self = from.justify_self,
        _ => {}
    }
}
