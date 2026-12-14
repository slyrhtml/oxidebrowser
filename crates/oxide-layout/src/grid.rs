//! Grid layout: placing items, sizing tracks and aligning items in their
//! areas.
//!
//! Track sizing follows the specification's order (content, then up to limits,
//! then `fr`, then stretching) without its finer points: there is no baseline
//! alignment, and an item spanning several tracks shares what it needs equally
//! between them.

use oxide_style::{
    Align, Area, Breadth, ComputedStyle, Distribution, GridLine, GridStyle, Length, MAX_TRACKS,
    RepeatKind, Template, Track,
};

use crate::{
    BoxFragment,
    block::{Containing, Context, padding},
    boxes::{BoxContent, LayoutBox},
    flex::{Container, distribute},
};

/// Most tracks an item can span.
const MAX_SPAN: usize = 100;

/// Most tracks that items placed automatically can add.
const MAX_IMPLICIT: usize = 100_000;

/// Past this many items `dense` is ignored, since looking for holes from the
/// start each time grows with the square of the count.
const MAX_DENSE: usize = 2000;

/// Where an item sits along one axis.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Span {
    start: usize,
    len: usize,
}

/// What an item asks of the tracks it spans.
#[derive(Debug, Clone, Copy)]
struct Wants {
    span: Span,
    /// The smallest and the natural size of its margin box.
    min: f32,
    max: f32,
    /// What it holds an `auto` track open to when space is short.
    least: f32,
}

struct Item<'t> {
    node: &'t LayoutBox,
    column: Span,
    row: Span,
}

/// An item's position along one axis before automatic placement.
#[derive(Debug, Clone, Copy)]
struct Request {
    start: Option<usize>,
    len: usize,
}

/// Turns an item's two lines into a position, given the explicit track count.
fn request(
    start: &GridLine,
    end: &GridLine,
    explicit: usize,
    named: impl Fn(&str, bool) -> Option<usize>,
) -> Request {
    let resolve = |line: &GridLine, is_end: bool| match line {
        GridLine::Number(n) if *n > 0 => Some(*n as usize - 1),
        // Counted back from the last explicit line.
        GridLine::Number(n) => Some((explicit + 1).saturating_sub(n.unsigned_abs() as usize)),
        GridLine::Name(name) => named(name, is_end),
        GridLine::Auto | GridLine::Span(_) => None,
    };
    let span = |line: &GridLine| match line {
        GridLine::Span(n) => *n,
        _ => 1,
    };
    let (first, last) = (resolve(start, false), resolve(end, true));
    let (start_at, len) = match (first, last) {
        (Some(a), Some(b)) if a == b => (Some(a), 1),
        (Some(a), Some(b)) => (Some(a.min(b)), a.abs_diff(b)),
        (Some(a), None) => (Some(a), span(end)),
        (None, Some(b)) => (Some(b.saturating_sub(span(start))), span(start)),
        (None, None) => (
            None,
            if matches!(start, GridLine::Span(_)) {
                span(start)
            } else {
                span(end)
            },
        ),
    };
    let len = len.clamp(1, MAX_SPAN);
    Request {
        start: start_at.map(|s| s.min(MAX_TRACKS - len)),
        len,
    }
}

/// Which cells are taken, as intervals along the minor axis of each major
/// track. Intervals are kept in order and joined where they touch, so a full
/// track is quick to pass over.
#[derive(Default)]
struct Occupied(Vec<Vec<(usize, usize)>>);

impl Occupied {
    /// The first place at or after `from` on the minor axis where an item fits
    /// in the major tracks given, leaving it within `count`.
    fn room(&self, major: Span, from: usize, len: usize, count: usize) -> Option<usize> {
        let mut start = from;
        'search: while start + len <= count {
            for line in major.start..major.start + major.len {
                let Some(taken) = self.0.get(line) else {
                    continue;
                };
                // The first interval that ends after `start`.
                let next = taken.partition_point(|&(_, end)| end <= start);
                if let Some(&(a, b)) = taken.get(next)
                    && a < start + len
                {
                    start = b;
                    continue 'search;
                }
            }
            return Some(start);
        }
        None
    }

    fn take(&mut self, major: Span, minor: Span) {
        let end = major.start + major.len;
        if self.0.len() < end {
            self.0.resize_with(end, Vec::new);
        }
        for line in &mut self.0[major.start..end] {
            let (mut a, mut b) = (minor.start, minor.start + minor.len);
            let first = line.partition_point(|&(_, end)| end < a);
            let past = line.partition_point(|&(start, _)| start <= b);
            if first < past {
                a = a.min(line[first].0);
                b = b.max(line[past - 1].1);
            }
            line.splice(first..past.max(first), [(a, b)]);
        }
    }

    fn full(&self, line: usize, count: usize) -> bool {
        self.0
            .get(line)
            .is_some_and(|l| l.first() == Some(&(0, count)))
    }
}

/// Places every item. `requests` are (major, minor) pairs, the major axis being
/// the one that grows. Returns them placed, and the number of minor tracks.
fn place(
    requests: &[(Request, Request)],
    explicit: usize,
    dense: bool,
) -> (Vec<(Span, Span)>, usize) {
    let count = requests
        .iter()
        .map(|(_, minor)| minor.start.unwrap_or(0) + minor.len)
        .fold(explicit.max(1), usize::max)
        .min(MAX_TRACKS);
    let dense = dense && requests.len() <= MAX_DENSE;
    let mut taken = Occupied::default();
    let mut placed: Vec<Option<(Span, Span)>> = vec![None; requests.len()];
    let span = |start, len| Span { start, len };

    // Items with both positions given, then those fixed to a major track.
    for (i, (major, minor)) in requests.iter().enumerate() {
        if let (Some(a), Some(b)) = (major.start, minor.start) {
            let at = (span(a, major.len), span(b, minor.len));
            taken.take(at.0, at.1);
            placed[i] = Some(at);
        }
    }
    for (i, (major, minor)) in requests.iter().enumerate() {
        if let (Some(a), None) = (major.start, minor.start) {
            let major = span(a, major.len);
            let len = minor.len.min(count);
            // A full track leaves nothing but to overlap at its start.
            let start = taken.room(major, 0, len, count).unwrap_or(0);
            taken.take(major, span(start, len));
            placed[i] = Some((major, span(start, len)));
        }
    }

    // The rest, in order, following a cursor.
    let (mut line, mut across) = (0, 0);
    let mut first_open = 0;
    for (i, (major, minor)) in requests.iter().enumerate() {
        if placed[i].is_some() {
            continue;
        }
        if dense {
            while taken.full(first_open, count) {
                first_open += 1;
            }
            (line, across) = (first_open, 0);
        }
        let len = minor.len.min(count);
        let last = MAX_IMPLICIT - major.len;
        line = line.min(last);
        if let Some(start) = minor.start {
            if start < across {
                line += 1;
            }
            across = start;
            while line < last
                && taken.room(span(line, major.len), start, len, start + len) != Some(start)
            {
                line += 1;
            }
        } else {
            loop {
                if let Some(start) = taken.room(span(line, major.len), across, len, count) {
                    across = start;
                    break;
                }
                across = 0;
                if line >= last {
                    break;
                }
                line += 1;
            }
        }
        let at = (span(line.min(last), major.len), span(across, len));
        taken.take(at.0, at.1);
        placed[i] = Some(at);
    }
    (placed.into_iter().flatten().collect(), count)
}

/// A breadth that is a plain size, in pixels.
fn fixed(breadth: Breadth, available: Option<f32>) -> Option<f32> {
    match breadth {
        Breadth::Length(length) => length.resolve_in(available).map(|px| px.max(0.0)),
        _ => None,
    }
}

/// The tracks of a template, with any automatic repetition counted out.
fn expand(template: &Template, available: Option<f32>, gap: f32) -> Vec<Track> {
    let mut tracks = template.tracks.clone();
    let Some(repeat) = &template.repeat else {
        return tracks;
    };
    let size = |track: &Track| {
        fixed(track.max, available)
            .or_else(|| fixed(track.min, available))
            .unwrap_or(0.0)
    };
    let room = available.map_or(0.0, |available| {
        available - tracks.iter().map(|t| size(t) + gap).sum::<f32>()
    });
    let unit: f32 = repeat.tracks.iter().map(|t| size(t) + gap).sum();
    let times = if unit >= 1.0 {
        (((room + gap) / unit).floor().max(1.0) as usize).min(MAX_TRACKS / repeat.tracks.len())
    } else {
        1
    };
    let repeated = repeat.tracks.repeat(times.max(1));
    tracks.splice(repeat.at..repeat.at, repeated);
    tracks.truncate(MAX_TRACKS);
    tracks
}

/// Sizes the tracks of one axis. With no `available` size they are as large as
/// their content asks.
fn size_tracks(
    tracks: &[Track],
    wants: &[Wants],
    available: Option<f32>,
    gap: f32,
    stretch: bool,
) -> Vec<f32> {
    let count = tracks.len();
    let gaps = gap * count.saturating_sub(1) as f32;
    let mut base: Vec<f32> = tracks
        .iter()
        .map(|t| fixed(t.min, available).unwrap_or(0.0))
        .collect();
    // What content would like a track to be.
    let mut liked = vec![0.0_f32; count];
    let is_fr = |t: &Track| matches!(t.max, Breadth::Fr(_));
    let content_min = |t: &Track| fixed(t.min, available).is_none();
    let content_max = |t: &Track| fixed(t.max, available).is_none() && !is_fr(t);

    for want in wants.iter().filter(|w| w.span.len == 1) {
        let i = want.span.start;
        let track = &tracks[i];
        match track.min {
            _ if !content_min(track) => {}
            Breadth::MaxContent => base[i] = base[i].max(want.max),
            Breadth::MinContent => base[i] = base[i].max(want.min),
            // Without a space to fit, `auto` takes what the content needs.
            _ if available.is_none() => base[i] = base[i].max(want.min),
            _ => base[i] = base[i].max(want.least),
        }
        match track.max {
            Breadth::MinContent => liked[i] = liked[i].max(want.min),
            _ => liked[i] = liked[i].max(want.max),
        }
    }
    for want in wants.iter().filter(|w| w.span.len > 1) {
        let range = want.span.start..want.span.start + want.span.len;
        if tracks[range.clone()].iter().any(is_fr) {
            continue;
        }
        let between = gap * (want.span.len - 1) as f32;
        let share = |sizes: &mut [f32], need: f32, open: &dyn Fn(&Track) -> bool| {
            let have: f32 = sizes[range.clone()].iter().sum();
            let takers: Vec<usize> = range.clone().filter(|&i| open(&tracks[i])).collect();
            let extra = need - between - have;
            if extra > 0.0 && !takers.is_empty() {
                for &i in &takers {
                    sizes[i] += extra / takers.len() as f32;
                }
            }
        };
        let autos = tracks[range.clone()].iter().all(|t| t.min == Breadth::Auto);
        let need = if autos && available.is_some() {
            want.least
        } else {
            want.min
        };
        share(&mut base, need, &content_min);
        for i in range.clone() {
            liked[i] = liked[i].max(base[i]);
        }
        share(&mut liked, want.max, &content_max);
    }

    // How far each track may grow before fractions are shared out.
    let limit: Vec<f32> = tracks
        .iter()
        .enumerate()
        .map(|(i, track)| match track.max {
            Breadth::Fr(_) => base[i],
            Breadth::FitContent(most) => liked[i]
                .min(most.resolve_in(available).unwrap_or(f32::INFINITY))
                .max(base[i]),
            max => fixed(max, available).unwrap_or(liked[i]).max(base[i]),
        })
        .collect();
    match available {
        Some(available) => {
            // Equal shares, those with the least room to grow served first so
            // that what they cannot use goes to the rest.
            let mut open: Vec<usize> = (0..count).filter(|&i| base[i] < limit[i]).collect();
            open.sort_by(|&a, &b| (limit[a] - base[a]).total_cmp(&(limit[b] - base[b])));
            let mut free = available - gaps - base.iter().sum::<f32>();
            for (served, &i) in open.iter().enumerate() {
                if free <= 0.0 {
                    break;
                }
                let grown = (free / (open.len() - served) as f32).min(limit[i] - base[i]);
                base[i] += grown;
                free -= grown;
            }
        }
        None => base.clone_from(&limit),
    }

    let factor = |t: &Track| match t.max {
        Breadth::Fr(share) => Some(share),
        _ => None,
    };
    if tracks.iter().any(|t| factor(t).is_some()) {
        let unit = match available {
            Some(available) => {
                // A track whose content is wider than its share keeps its
                // content's size and leaves the rest to the others.
                let mut flexible: Vec<bool> = tracks.iter().map(|t| factor(t).is_some()).collect();
                // Each pass sets at least one track aside. A few are plenty for
                // real pages, and a limit keeps a contrived one from being slow.
                let mut passes = 0;
                loop {
                    let held: f32 = (0..count).filter(|&i| !flexible[i]).map(|i| base[i]).sum();
                    let shares: f32 = (0..count)
                        .filter(|&i| flexible[i])
                        .filter_map(|i| factor(&tracks[i]))
                        .sum();
                    let unit = (available - gaps - held).max(0.0) / shares.max(1.0);
                    let over: Vec<usize> = (0..count)
                        .filter(|&i| {
                            flexible[i] && factor(&tracks[i]).is_some_and(|f| unit * f < base[i])
                        })
                        .collect();
                    passes += 1;
                    if over.is_empty() || passes >= 16 {
                        break unit;
                    }
                    for i in over {
                        flexible[i] = false;
                    }
                }
            }
            None => (0..count)
                .filter_map(|i| Some(liked[i].max(base[i]) / factor(&tracks[i])?.max(1.0)))
                .fold(0.0, f32::max),
        };
        for (size, track) in base.iter_mut().zip(tracks) {
            if let Some(share) = factor(track) {
                *size = size.max(unit * share);
            }
        }
    }

    if stretch && let Some(available) = available {
        let free = available - gaps - base.iter().sum::<f32>();
        let autos: Vec<usize> = (0..count)
            .filter(|&i| tracks[i].max == Breadth::Auto)
            .collect();
        if free > 0.0 && !autos.is_empty() {
            for &i in &autos {
                base[i] += free / autos.len() as f32;
            }
        }
    }
    base
}

/// Where each track starts, and the size of an area across a span of them.
struct Axis {
    starts: Vec<f32>,
    sizes: Vec<f32>,
}

impl Axis {
    fn new(sizes: Vec<f32>, gap: f32, lead: f32, between: f32) -> Self {
        let mut at = lead;
        let starts = sizes
            .iter()
            .map(|size| {
                let start = at;
                at += size + gap + between;
                start
            })
            .collect();
        Self { starts, sizes }
    }

    fn area(&self, span: Span) -> (f32, f32) {
        let last = span.start + span.len - 1;
        let start = self.starts[span.start];
        (start, self.starts[last] + self.sizes[last] - start)
    }
}

/// The margins of an item, `None` being `auto`: top, right, bottom and left.
fn margins(style: &ComputedStyle, width: f32) -> [Option<f32>; 4] {
    [
        style.margin.top,
        style.margin.right,
        style.margin.bottom,
        style.margin.left,
    ]
    .map(|m| m.map(|l| l.resolve(width)))
}

/// The border and padding along each axis.
fn sides(style: &ComputedStyle, width: f32) -> (f32, f32) {
    let border = style.border_width();
    let padding = padding(style, width);
    (
        border.left + border.right + padding.left + padding.right,
        border.top + border.bottom + padding.top + padding.bottom,
    )
}

/// What an item holds an `auto` track open to, along one axis. It is what its
/// content needs, unless it has a minimum of its own, or scrolls or clips:
/// then what it holds need not fit.
fn least(
    style: &ComputedStyle,
    (size, min_size): (Option<Length>, Option<Length>),
    inside: f32,
    around: f32,
    content: f32,
) -> f32 {
    let floor = match (size, min_size) {
        (Some(Length::Px(_)), _) => return content,
        (_, Some(Length::Px(px))) => px,
        _ if style.clips() => 0.0,
        _ => return content,
    };
    let border_box = if style.border_box {
        floor.max(inside)
    } else {
        floor + inside
    };
    (border_box + around).min(content)
}

/// Where a box of size `taken` goes in `room`, given its two margins.
fn align(how: Align, before: Option<f32>, after: Option<f32>, spare: f32) -> f32 {
    match (before, after) {
        (None, None) => (spare / 2.0).max(0.0),
        (None, Some(_)) => spare.max(0.0),
        (Some(_), None) => 0.0,
        _ => match how {
            Align::End => spare,
            Align::Center => spare / 2.0,
            Align::Start | Align::Stretch => 0.0,
        },
    }
}

fn length_gap(length: Length, base: Option<f32>) -> f32 {
    length.resolve_in(base).unwrap_or(0.0).max(0.0)
}

/// The line an item means by a name, along one axis. An area names its own
/// edges, and `name` alone also finds a line called `name-start` or `name-end`
/// before one called just `name`.
fn named_line(
    name: &str,
    is_end: bool,
    areas: &[Area],
    edges: impl Fn(&Area) -> (usize, usize),
    lines: &[(&str, usize)],
) -> Option<usize> {
    let area = |name: &str| areas.iter().find(|a| a.name == name);
    let line = |wanted: &dyn Fn(&str) -> bool| {
        lines
            .iter()
            .find_map(|&(name, at)| wanted(name).then_some(at))
    };
    let side = if is_end { "-end" } else { "-start" };
    area(name)
        .map(|a| {
            let (start, end) = edges(a);
            if is_end { end } else { start }
        })
        .or_else(|| line(&|l| l.strip_suffix(side) == Some(name)))
        .or_else(|| line(&|l| l == name))
        .or_else(|| {
            // The edge of an area asked for by its full name.
            let (start, end) = (name.strip_suffix("-start"), name.strip_suffix("-end"));
            start
                .and_then(area)
                .map(|a| edges(a).0)
                .or_else(|| end.and_then(area).map(|a| edges(a).1))
        })
}

/// A template's line names at the lines they fall on once `count` tracks have
/// come of it.
fn line_names(template: &Template, count: usize) -> Vec<(&str, usize)> {
    let repeated = count.saturating_sub(template.tracks.len());
    let mut names: Vec<(&str, usize)> = template
        .names
        .iter()
        .map(|n| {
            let after = if n.after_repeat { repeated } else { 0 };
            (&*n.name, n.line + after)
        })
        .collect();
    // The first line of a name is the one that counts.
    names.sort_by_key(|&(_, line)| line);
    names
}

/// The items in their tracks, and the tracks of each axis.
struct Plan<'t> {
    items: Vec<Item<'t>>,
    columns: Vec<Track>,
    rows: Vec<Track>,
}

/// Places the items of a container `width` wide, if that is known.
fn plan<'t>(
    style: &ComputedStyle,
    children: &'t [LayoutBox],
    width: Option<f32>,
    height: Option<f32>,
) -> Plan<'t> {
    let grid: &GridStyle = style.grid();
    let column_gap = length_gap(style.flex.column_gap, width);
    let row_gap = length_gap(style.flex.row_gap, height);
    let explicit_columns = expand(&grid.columns, width, column_gap);
    let explicit_rows = expand(&grid.rows, height, row_gap);
    let column_count = grid
        .areas
        .iter()
        .map(|a| a.columns.1)
        .fold(explicit_columns.len(), usize::max);
    let row_count = grid
        .areas
        .iter()
        .map(|a| a.rows.1)
        .fold(explicit_rows.len(), usize::max);

    let column_names = line_names(&grid.columns, explicit_columns.len());
    let row_names = line_names(&grid.rows, explicit_rows.len());

    let mut nodes: Vec<&LayoutBox> = children.iter().filter(|c| !c.style.out_of_flow()).collect();
    nodes.sort_by_key(|n| n.style.flex.order);
    let requests: Vec<(Request, Request)> = nodes
        .iter()
        .map(|node| {
            let item = node.style.grid();
            let columns = request(
                &item.column_start,
                &item.column_end,
                column_count,
                |name, end| named_line(name, end, &grid.areas, |a| a.columns, &column_names),
            );
            let rows = request(&item.row_start, &item.row_end, row_count, |name, end| {
                named_line(name, end, &grid.areas, |a| a.rows, &row_names)
            });
            // The major axis is the one that grows as items are added.
            if grid.flow_column {
                (columns, rows)
            } else {
                (rows, columns)
            }
        })
        .collect();
    let minor_explicit = if grid.flow_column {
        row_count
    } else {
        column_count
    };
    let (placed, minor_count) = place(&requests, minor_explicit, grid.dense);
    let items: Vec<Item<'t>> = nodes
        .into_iter()
        .zip(placed)
        .map(|(node, (major, minor))| {
            let (column, row) = if grid.flow_column {
                (major, minor)
            } else {
                (minor, major)
            };
            Item { node, column, row }
        })
        .collect();

    let major_count = items
        .iter()
        .map(|i| {
            let span = if grid.flow_column { i.column } else { i.row };
            span.start + span.len
        })
        .max()
        .unwrap_or(0)
        .max(if grid.flow_column {
            column_count
        } else {
            row_count
        });
    let (columns_needed, rows_needed) = if grid.flow_column {
        (major_count, minor_count)
    } else {
        (minor_count, major_count)
    };
    // Tracks past the template take their size from `grid-auto-*`.
    let fill = |mut tracks: Vec<Track>, needed: usize, auto: &[Track]| {
        let explicit = tracks.len();
        while tracks.len() < needed {
            let next = auto
                .get((tracks.len() - explicit) % auto.len().max(1))
                .copied()
                .unwrap_or(Track::AUTO);
            tracks.push(next);
        }
        tracks
    };
    let mut columns = fill(explicit_columns, columns_needed, &grid.auto_columns);
    let rows = fill(explicit_rows, rows_needed, &grid.auto_rows);

    // `auto-fit` drops the repeated columns that nothing landed in.
    if grid
        .columns
        .repeat
        .as_ref()
        .is_some_and(|r| r.kind == RepeatKind::Fit)
    {
        let used = items
            .iter()
            .map(|i| i.column.start + i.column.len)
            .max()
            .unwrap_or(1);
        columns.truncate(used.max(grid.columns.tracks.len()).max(1));
    }
    // Every item lies within the tracks.
    let mut items = items;
    for item in &mut items {
        for (span, count) in [
            (&mut item.column, columns.len()),
            (&mut item.row, rows.len()),
        ] {
            span.len = span.len.min(count).max(1);
            span.start = span.start.min(count.saturating_sub(span.len));
        }
    }
    Plan {
        items,
        columns,
        rows,
    }
}

impl<'t> Context<'_, 't> {
    /// The narrowest a grid can be made, and how wide it would like to be.
    pub(crate) fn grid_widths(
        &mut self,
        style: &ComputedStyle,
        children: &'t [LayoutBox],
    ) -> (f32, f32) {
        let gap = length_gap(style.flex.column_gap, None);
        let plan = plan(style, children, None, None);
        let wants: Vec<Wants> = plan
            .items
            .iter()
            .map(|item| {
                let (min, max) = self.outer_widths(item.node);
                Wants {
                    span: item.column,
                    min,
                    max,
                    least: min,
                }
            })
            .collect();
        let total = |columns: &[Track], wants: &[Wants]| {
            let sizes = size_tracks(columns, wants, None, gap, false);
            sizes.iter().sum::<f32>() + gap * sizes.len().saturating_sub(1) as f32
        };
        let widest = total(&plan.columns, &wants);
        // At its narrowest, a share of the free space is a share of nothing.
        let rigid: Vec<Track> = plan
            .columns
            .iter()
            .map(|&track| match track.max {
                Breadth::Fr(_) => Track {
                    max: Breadth::Length(Length::ZERO),
                    ..track
                },
                _ => track,
            })
            .collect();
        let narrow: Vec<Wants> = wants
            .iter()
            .filter(|w| {
                let spanned = &plan.columns[w.span.start..w.span.start + w.span.len];
                w.span.len == 1 || !spanned.iter().any(|t| matches!(t.max, Breadth::Fr(_)))
            })
            .map(|w| Wants { max: w.min, ..*w })
            .collect();
        (total(&rigid, &narrow).min(widest), widest)
    }

    /// Lays out the items of a grid. Returns them and the height of the
    /// content.
    pub(crate) fn grid(
        &mut self,
        style: &ComputedStyle,
        children: &'t [LayoutBox],
        area: Container,
    ) -> (Vec<BoxFragment>, f32) {
        for child in children.iter().filter(|c| c.style.out_of_flow()) {
            self.defer(child, area.x, area.y);
        }
        let grid = style.grid();
        let flex = style.flex;
        let column_gap = length_gap(flex.column_gap, Some(area.width));
        let row_gap = length_gap(flex.row_gap, area.height);
        let plan = plan(style, children, Some(area.width), area.height);
        if plan.items.is_empty() && plan.rows.is_empty() {
            return (Vec::new(), 0.0);
        }

        let wants: Vec<Wants> = plan
            .items
            .iter()
            .map(|item| {
                let (min, max) = self.outer_widths(item.node);
                let own = &item.node.style;
                let margin = margins(own, area.width);
                let around = margin[1].unwrap_or(0.0) + margin[3].unwrap_or(0.0);
                let (inside, _) = sides(own, area.width);
                Wants {
                    span: item.column,
                    min,
                    max,
                    least: least(own, (own.width, own.min_width), inside, around, min),
                }
            })
            .collect();
        let widths = size_tracks(
            &plan.columns,
            &wants,
            Some(area.width),
            column_gap,
            flex.justify_content == Distribution::Normal,
        );
        let spread = |how, sizes: &[f32], gap: f32, room: f32| {
            let used = sizes.iter().sum::<f32>() + gap * sizes.len().saturating_sub(1) as f32;
            distribute(how, room - used, sizes.len())
        };
        let (lead, between) = spread(flex.justify_content, &widths, column_gap, area.width);
        let columns = Axis::new(widths, column_gap, lead, between);

        // Each item's width, and the height that follows from it.
        let mut sized = Vec::with_capacity(plan.items.len());
        let mut tall = Vec::with_capacity(plan.items.len());
        for item in &plan.items {
            let node = item.node;
            let own = &node.style;
            let (_, width) = columns.area(item.column);
            let margin = margins(own, width);
            let (horizontal, _) = sides(own, width);
            let justify = own.grid().justify_self.unwrap_or(grid.justify_items);
            let stretches = justify == Align::Stretch
                && own.width.is_none()
                && margin[1].is_some()
                && margin[3].is_some()
                && !matches!(node.content, BoxContent::Replaced(_));
            let content = if stretches {
                let limit = |length: Length| {
                    let px = length.resolve(width);
                    if own.border_box { px - horizontal } else { px }
                };
                let room = width - margin[1].unwrap_or(0.0) - margin[3].unwrap_or(0.0) - horizontal;
                room.min(own.max_width.map_or(f32::INFINITY, limit))
                    .max(own.min_width.map_or(0.0, limit))
                    .max(0.0)
            } else {
                self.shrink_to_fit(node, width)
            };
            let containing = Containing {
                width,
                height: None,
            };
            let height = self.probe(node, containing, content, None)
                + margin[0].unwrap_or(0.0)
                + margin[2].unwrap_or(0.0);
            sized.push((content, margin, justify));
            let around = margin[0].unwrap_or(0.0) + margin[2].unwrap_or(0.0);
            let (_, inside) = sides(own, width);
            tall.push(Wants {
                span: item.row,
                min: height,
                max: height,
                least: least(own, (own.height, own.min_height), inside, around, height),
            });
        }

        let stretch_rows = flex.align_content == Distribution::Normal;
        let mut heights = size_tracks(&plan.rows, &tall, area.height, row_gap, stretch_rows);
        let total = |sizes: &[f32]| {
            sizes.iter().sum::<f32>() + row_gap * sizes.len().saturating_sub(1) as f32
        };
        // A container with only limits on its height is sized again against
        // the one its content runs into.
        if area.height.is_none() {
            let content = total(&heights);
            let limited = content.min(area.max_height).max(area.min_height);
            if limited != content {
                heights = size_tracks(&plan.rows, &tall, Some(limited), row_gap, stretch_rows);
            }
        }
        let height = area
            .height
            .unwrap_or_else(|| total(&heights).min(area.max_height).max(area.min_height));
        let (lead, between) = spread(flex.align_content, &heights, row_gap, height);
        let rows = Axis::new(heights, row_gap, lead, between);

        let mut fragments = Vec::with_capacity(plan.items.len());
        for (item, (width, mut margin, justify)) in plan.items.iter().zip(sized) {
            let node = item.node;
            let own = &node.style;
            let (left, across) = columns.area(item.column);
            let (top, down) = rows.area(item.row);
            let containing = Containing {
                width: across,
                height: Some(down),
            };
            let (horizontal, vertical) = sides(own, across);
            let alignment = own.flex.align_self.unwrap_or(flex.align_items);
            let stretches = alignment == Align::Stretch
                && own.height.is_none()
                && margin[0].is_some()
                && margin[2].is_some()
                && !matches!(node.content, BoxContent::Replaced(_));
            let forced = stretches.then(|| {
                let limit = |length: Length| {
                    let px = length.resolve(down);
                    if own.border_box { px - vertical } else { px }
                };
                (down - margin[0].unwrap_or(0.0) - margin[2].unwrap_or(0.0) - vertical)
                    .min(own.max_height.map_or(f32::INFINITY, limit))
                    .max(own.min_height.map_or(0.0, limit))
                    .max(0.0)
            });
            let start = self.mark();
            let mut loose = self.lay(node, containing, width, forced);
            let taken = loose.fragment.rect.height;
            let spare_across =
                across - width - horizontal - margin[1].unwrap_or(0.0) - margin[3].unwrap_or(0.0);
            let spare_down = down - taken - margin[0].unwrap_or(0.0) - margin[2].unwrap_or(0.0);
            let x = align(justify, margin[3], margin[1], spare_across);
            let y = align(alignment, margin[0], margin[2], spare_down);
            // The shift for `auto` margins is part of `x` and `y`.
            for side in &mut margin {
                side.get_or_insert(0.0);
            }
            loose.margin = margin.map(|m| m.unwrap_or(0.0));
            let mut fragment = self.settle(loose, area.x + left + x, area.y + top + y);
            self.offset_relative(&mut fragment, own, containing, start);
            fragments.push(fragment);
        }
        (fragments, height)
    }
}
