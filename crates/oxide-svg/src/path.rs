//! Outlines: the `d` attribute and the basic shapes.

use crate::geometry::{Point, point};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Segment {
    Move(Point),
    Line(Point),
    Cubic(Point, Point, Point),
    Close,
}

/// How far along a quarter circle its control points sit.
const QUARTER: f32 = 0.552_284_8;

/// Reads numbers written as SVG allows them, run together where unambiguous.
struct Scanner<'a> {
    text: &'a [u8],
    at: usize,
}

impl Scanner<'_> {
    fn skip(&mut self) {
        while self
            .text
            .get(self.at)
            .is_some_and(|&c| c.is_ascii_whitespace() || c == b',')
        {
            self.at += 1;
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.at;
        while self.text.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
        }
        self.at - start
    }

    fn take(&mut self, wanted: &[u8]) -> bool {
        let found = self.text.get(self.at).is_some_and(|c| wanted.contains(c));
        self.at += usize::from(found);
        found
    }

    fn number(&mut self) -> Option<f32> {
        self.skip();
        let start = self.at;
        self.take(b"+-");
        let mut digits = self.digits();
        if self.take(b".") {
            digits += self.digits();
        }
        if digits == 0 {
            self.at = start;
            return None;
        }
        let exponent = self.at;
        if self.take(b"eE") {
            self.take(b"+-");
            if self.digits() == 0 {
                self.at = exponent;
            }
        }
        let text = std::str::from_utf8(&self.text[start..self.at]).ok()?;
        text.parse().ok().filter(|n: &f32| n.is_finite())
    }

    /// An arc flag, which may touch what follows it.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        if self.take(b"0") {
            Some(false)
        } else {
            self.take(b"1").then_some(true)
        }
    }

    fn pair(&mut self) -> Option<Point> {
        Some(point(self.number()?, self.number()?))
    }

    fn command(&mut self) -> Option<u8> {
        self.skip();
        let found = *self.text.get(self.at)?;
        found.is_ascii_alphabetic().then(|| {
            self.at += 1;
            found
        })
    }
}

/// Every number at the start of `text`.
pub(crate) fn numbers(text: &str) -> Vec<f32> {
    let mut scanner = Scanner {
        text: text.as_bytes(),
        at: 0,
    };
    std::iter::from_fn(|| scanner.number()).collect()
}

/// The `d` attribute, up to the first thing wrong with it, as the standard
/// asks, and to at most `most` segments.
pub(crate) fn parse(text: &str, most: usize) -> Vec<Segment> {
    let mut scanner = Scanner {
        text: text.as_bytes(),
        at: 0,
    };
    let mut out = Vec::new();
    let (mut at, mut start) = (Point::default(), Point::default());
    // The last control point of a cubic or quadratic, for the smooth commands.
    let (mut cubic, mut quadratic): (Option<Point>, Option<Point>) = (None, None);
    let mut command = 0u8;
    while out.len() < most {
        if let Some(next) = scanner.command() {
            command = next;
        } else if command == 0 || command.eq_ignore_ascii_case(&b'z') {
            break;
        }
        if out.is_empty() && !command.eq_ignore_ascii_case(&b'm') {
            break;
        }
        let origin = if command.is_ascii_lowercase() {
            at
        } else {
            Point::default()
        };
        let read = |s: &mut Scanner| s.pair().map(|p| point(p.x + origin.x, p.y + origin.y));
        // A smooth curve's first control mirrors the one before.
        let here = at;
        let mirror =
            |c: Option<Point>| c.map_or(here, |c| point(2.0 * here.x - c.x, 2.0 * here.y - c.y));
        let (mut next_cubic, mut next_quadratic) = (None, None);
        let done = (|| {
            match command.to_ascii_lowercase() {
                b'm' => {
                    at = read(&mut scanner)?;
                    start = at;
                    out.push(Segment::Move(at));
                    // Further pairs are lines.
                    command = if command == b'm' { b'l' } else { b'L' };
                }
                b'l' => {
                    at = read(&mut scanner)?;
                    out.push(Segment::Line(at));
                }
                b'h' => {
                    let x = scanner.number()? + origin.x;
                    at = point(x, at.y);
                    out.push(Segment::Line(at));
                }
                b'v' => {
                    let y = scanner.number()? + origin.y;
                    at = point(at.x, y);
                    out.push(Segment::Line(at));
                }
                b'c' | b's' => {
                    let first = if command.eq_ignore_ascii_case(&b'c') {
                        read(&mut scanner)?
                    } else {
                        mirror(cubic)
                    };
                    let second = read(&mut scanner)?;
                    at = read(&mut scanner)?;
                    out.push(Segment::Cubic(first, second, at));
                    next_cubic = Some(second);
                }
                b'q' | b't' => {
                    let control = if command.eq_ignore_ascii_case(&b'q') {
                        read(&mut scanner)?
                    } else {
                        mirror(quadratic)
                    };
                    let from = at;
                    at = read(&mut scanner)?;
                    let toward = |end: Point| {
                        point(
                            end.x + (control.x - end.x) * 2.0 / 3.0,
                            end.y + (control.y - end.y) * 2.0 / 3.0,
                        )
                    };
                    out.push(Segment::Cubic(toward(from), toward(at), at));
                    next_quadratic = Some(control);
                }
                b'a' => {
                    let (rx, ry) = (scanner.number()?, scanner.number()?);
                    let turn = scanner.number()?;
                    let (large, sweep) = (scanner.flag()?, scanner.flag()?);
                    let from = at;
                    at = read(&mut scanner)?;
                    arc(&mut out, from, (rx, ry), turn, large, sweep, at);
                }
                b'z' => {
                    at = start;
                    out.push(Segment::Close);
                }
                _ => return None,
            }
            Some(())
        })();
        if done.is_none() {
            break;
        }
        (cubic, quadratic) = (next_cubic, next_quadratic);
    }
    out
}

/// An elliptical arc as cubic curves, following the conversion in the SVG
/// standard's implementation notes.
fn arc(
    out: &mut Vec<Segment>,
    from: Point,
    (rx, ry): (f32, f32),
    turn: f32,
    large: bool,
    sweep: bool,
    to: Point,
) {
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if from == to {
        return;
    }
    if rx < 1.0e-6 || ry < 1.0e-6 {
        out.push(Segment::Line(to));
        return;
    }
    let (sin, cos) = turn.to_radians().sin_cos();
    let (hx, hy) = ((from.x - to.x) / 2.0, (from.y - to.y) / 2.0);
    let (x1, y1) = (cos * hx + sin * hy, -sin * hx + cos * hy);
    // Radii too small to reach are grown until they just do.
    let reach = (x1 / rx).powi(2) + (y1 / ry).powi(2);
    if reach > 1.0 {
        rx *= reach.sqrt();
        ry *= reach.sqrt();
    }
    let (a, b) = ((rx * y1).powi(2), (ry * x1).powi(2));
    let mut factor = (((rx * ry).powi(2) - a - b) / (a + b)).max(0.0).sqrt();
    if large == sweep {
        factor = -factor;
    }
    let (cx1, cy1) = (factor * rx * y1 / ry, -factor * ry * x1 / rx);
    let center = point(
        cos * cx1 - sin * cy1 + (from.x + to.x) / 2.0,
        sin * cx1 + cos * cy1 + (from.y + to.y) / 2.0,
    );
    let angle = |x: f32, y: f32| y.atan2(x);
    let begin = angle((x1 - cx1) / rx, (y1 - cy1) / ry);
    let mut span = angle((-x1 - cx1) / rx, (-y1 - cy1) / ry) - begin;
    let whole = std::f32::consts::TAU;
    if sweep && span < 0.0 {
        span += whole;
    } else if !sweep && span > 0.0 {
        span -= whole;
    }
    if !span.is_finite() || !center.x.is_finite() || !center.y.is_finite() {
        out.push(Segment::Line(to));
        return;
    }
    // Rounding must not add a piece to a span of exactly so many quarters.
    let pieces = (span.abs() / std::f32::consts::FRAC_PI_2 - 1e-3)
        .ceil()
        .clamp(1.0, 4.0);
    let each = span / pieces;
    let handle = 4.0 / 3.0 * (each / 4.0).tan();
    let on = |x: f32, y: f32| {
        point(
            center.x + cos * rx * x - sin * ry * y,
            center.y + sin * rx * x + cos * ry * y,
        )
    };
    let mut start = begin;
    for piece in 0..pieces as u32 {
        let end = start + each;
        let (s0, c0) = start.sin_cos();
        let (s1, c1) = end.sin_cos();
        // The last piece ends exactly where the arc was asked to.
        let ends = if piece + 1 == pieces as u32 {
            to
        } else {
            on(c1, s1)
        };
        out.push(Segment::Cubic(
            on(c0 - handle * s0, s0 + handle * c0),
            on(c1 + handle * s1, s1 - handle * c1),
            ends,
        ));
        start = end;
    }
}

pub(crate) fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Vec<Segment> {
    if rx <= 0.0 || ry <= 0.0 {
        return Vec::new();
    }
    rect(cx - rx, cy - ry, 2.0 * rx, 2.0 * ry, rx, ry)
}

/// A rectangle with corners rounded by `rx` and `ry`.
pub(crate) fn rect(x: f32, y: f32, width: f32, height: f32, rx: f32, ry: f32) -> Vec<Segment> {
    if width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }
    let (rx, ry) = (rx.clamp(0.0, width / 2.0), ry.clamp(0.0, height / 2.0));
    let (right, bottom) = (x + width, y + height);
    if rx == 0.0 || ry == 0.0 {
        return vec![
            Segment::Move(point(x, y)),
            Segment::Line(point(right, y)),
            Segment::Line(point(right, bottom)),
            Segment::Line(point(x, bottom)),
            Segment::Close,
        ];
    }
    let (cx, cy) = (rx * (1.0 - QUARTER), ry * (1.0 - QUARTER));
    vec![
        Segment::Move(point(x + rx, y)),
        Segment::Line(point(right - rx, y)),
        Segment::Cubic(
            point(right - cx, y),
            point(right, y + cy),
            point(right, y + ry),
        ),
        Segment::Line(point(right, bottom - ry)),
        Segment::Cubic(
            point(right, bottom - cy),
            point(right - cx, bottom),
            point(right - rx, bottom),
        ),
        Segment::Line(point(x + rx, bottom)),
        Segment::Cubic(
            point(x + cx, bottom),
            point(x, bottom - cy),
            point(x, bottom - ry),
        ),
        Segment::Line(point(x, y + ry)),
        Segment::Cubic(point(x, y + cy), point(x + cx, y), point(x + rx, y)),
        Segment::Close,
    ]
}

/// The `points` of a polyline or polygon.
pub(crate) fn polygon(text: &str, closed: bool, most: usize) -> Vec<Segment> {
    let numbers = numbers(text);
    let mut out: Vec<Segment> = numbers
        .as_chunks::<2>()
        .0
        .iter()
        .take(most)
        .enumerate()
        .map(|(i, pair)| {
            let at = point(pair[0], pair[1]);
            if i == 0 {
                Segment::Move(at)
            } else {
                Segment::Line(at)
            }
        })
        .collect();
    if closed && !out.is_empty() {
        out.push(Segment::Close);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_may_run_together() {
        assert_eq!(numbers("1.5.5-2e1,3"), [1.5, 0.5, -20.0, 3.0]);
    }

    #[test]
    fn commands_relative_and_repeated() {
        let p = |x, y| point(x, y);
        assert_eq!(
            parse("M1 1 3 1v2h-2z l1 0", 100),
            [
                Segment::Move(p(1.0, 1.0)),
                // Pairs after a move are lines.
                Segment::Line(p(3.0, 1.0)),
                Segment::Line(p(3.0, 3.0)),
                Segment::Line(p(1.0, 3.0)),
                Segment::Close,
                // After closing, drawing starts from the subpath's start.
                Segment::Line(p(2.0, 1.0)),
            ]
        );
        // What comes before an error is kept.
        assert_eq!(parse("M0 0 L1 1 L nonsense", 100).len(), 2);
        assert!(parse("L1 1", 100).is_empty());
        assert_eq!(parse("M0 0 1 1 2 2 3 3", 2).len(), 2);
    }

    #[test]
    fn arcs_end_where_asked_even_when_flags_run_together() {
        let segments = parse("M0 0a10 10 0 0110 10", 100);
        let Some(&Segment::Cubic(_, _, end)) = segments.last() else {
            panic!("{segments:?}");
        };
        assert_eq!(end, point(10.0, 10.0));
        // A half circle, with radii too small to reach, is grown to reach.
        let segments = parse("M0 0 A1 1 0 0 1 20 0", 100);
        assert_eq!(segments.len(), 3);
        let Segment::Cubic(_, _, top) = segments[1] else {
            panic!("{segments:?}");
        };
        assert!(
            (top.x - 10.0).abs() < 0.01 && (top.y + 10.0).abs() < 0.01,
            "{top:?}"
        );
    }
}
