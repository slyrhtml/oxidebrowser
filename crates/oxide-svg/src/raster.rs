//! Draws a [`Scene`] into pixels, smoothing edges by how much of each pixel a
//! shape covers.

use oxide_style::{Color, LineCap, LineJoin};

use crate::{
    geometry::{Matrix, Point, point},
    path::Segment,
    scene::{Brush, Gradient, Line, Scene, Shape, Spread, Stroke},
};

/// Longest side of a drawing.
pub const MAX_SIDE: u32 = 2048;
/// Pixels that may be worked over in one drawing, counting each shape's box.
const MAX_WORK: usize = 64_000_000;
/// Points one shape may be broken into.
const MAX_POINTS: usize = 200_000;
/// Dashes one stroke may be cut into.
const MAX_PIECES: usize = 20_000;

/// A run of straight lines, and whether it returns to where it began.
type Polyline = (Vec<Point>, bool);

impl Scene {
    /// The picture at this size, as straight RGBA bytes.
    pub fn rasterize(&self, width: u32, height: u32) -> Vec<u8> {
        let (width, height) = (width.min(MAX_SIDE) as usize, height.min(MAX_SIDE) as usize);
        let mut canvas = Canvas {
            width,
            height,
            pixels: vec![[0; 4]; width * height],
            work: MAX_WORK,
        };
        if width > 0 && height > 0 {
            let to_pixels = self.aspect.place(self.view, width as f32, height as f32);
            for shape in &self.shapes {
                canvas.shape(shape, to_pixels.then_within(shape.to_view));
            }
        }
        canvas.straight()
    }
}

struct Canvas {
    width: usize,
    height: usize,
    /// Premultiplied.
    pixels: Vec<[u8; 4]>,
    work: usize,
}

impl Canvas {
    fn shape(&mut self, shape: &Shape, matrix: Matrix) {
        let stretch = matrix.stretch();
        if !stretch.is_finite() || stretch <= 0.0 {
            return;
        }
        // A quarter of a pixel, in the shape's own units.
        let tolerance = 0.25 / stretch;
        let lines = flatten(&shape.path, tolerance);
        if let Some((brush, even_odd)) = &shape.fill {
            let polygons: Vec<Vec<Point>> = lines
                .iter()
                .map(|(points, _)| points.iter().map(|&p| matrix.apply(p)).collect())
                .collect();
            self.paint(&polygons, *even_odd, brush, matrix);
        }
        if let Some(stroke) = &shape.stroke {
            let polygons: Vec<Vec<Point>> = outline(&lines, stroke, tolerance)
                .into_iter()
                .map(|polygon| polygon.into_iter().map(|p| matrix.apply(p)).collect())
                .collect();
            self.paint(&polygons, false, &stroke.brush, matrix);
        }
    }

    fn paint(&mut self, polygons: &[Vec<Point>], even_odd: bool, brush: &Brush, matrix: Matrix) {
        let mut low = point(f32::MAX, f32::MAX);
        let mut high = point(f32::MIN, f32::MIN);
        for p in polygons.iter().flatten() {
            if !(p.x.is_finite() && p.y.is_finite()) {
                return;
            }
            low = point(low.x.min(p.x), low.y.min(p.y));
            high = point(high.x.max(p.x), high.y.max(p.y));
        }
        let left = low.x.floor().clamp(0.0, self.width as f32) as usize;
        let top = low.y.floor().clamp(0.0, self.height as f32) as usize;
        let right = high.x.ceil().clamp(0.0, self.width as f32) as usize;
        let bottom = high.y.ceil().clamp(0.0, self.height as f32) as usize;
        if right <= left || bottom <= top {
            return;
        }
        let area = (right - left) * (bottom - top);
        if area > self.work {
            self.work = 0;
            return;
        }
        self.work -= area;

        let mut coverage = Coverage::new(right - left, bottom - top);
        let shift = |p: Point| point(p.x - left as f32, p.y - top as f32);
        for polygon in polygons {
            for (i, &from) in polygon.iter().enumerate() {
                let to = polygon[(i + 1) % polygon.len()];
                coverage.edge(shift(from), shift(to));
            }
        }
        let shader = Shader::new(brush, matrix);
        for y in top..bottom {
            let mut winding = 0.0;
            for x in left..right {
                winding += coverage.cells[(y - top) * coverage.stride + (x - left)];
                let covered = if even_odd {
                    let folded = winding.abs() % 2.0;
                    if folded > 1.0 { 2.0 - folded } else { folded }
                } else {
                    winding.abs().min(1.0)
                };
                if covered > 1.0 / 512.0 {
                    let color = shader.at(point(x as f32 + 0.5, y as f32 + 0.5));
                    over(&mut self.pixels[y * self.width + x], color, covered);
                }
            }
        }
    }

    fn straight(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels.len() * 4);
        for [r, g, b, a] in self.pixels {
            let plain = |c: u8| {
                if a == 0 {
                    0
                } else {
                    ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
                }
            };
            out.extend([plain(r), plain(g), plain(b), a]);
        }
        out
    }
}

/// Draws a premultiplied color, from 0 to 1, over a pixel.
fn over(pixel: &mut [u8; 4], color: [f32; 4], covered: f32) {
    let keep = 1.0 - color[3] * covered;
    for (under, over) in pixel.iter_mut().zip(color) {
        *under = (over * covered * 255.0 + f32::from(*under) * keep + 0.5).min(255.0) as u8;
    }
}

/// What each edge adds to the winding of the pixels to its right, so that a
/// running sum along a row gives how much of each pixel is inside.
struct Coverage {
    width: usize,
    height: usize,
    stride: usize,
    cells: Vec<f32>,
}

impl Coverage {
    fn new(width: usize, height: usize) -> Self {
        let stride = width + 2;
        Self {
            width,
            height,
            stride,
            cells: vec![0.0; stride * height],
        }
    }

    /// Adds an edge, cutting it to the rows there are. What is off the left
    /// or right is pressed against that side, where it still counts.
    fn edge(&mut self, from: Point, to: Point) {
        if from.y == to.y {
            return;
        }
        let (width, height) = (self.width as f32, self.height as f32);
        // Where along the edge it crosses each side of the box.
        let mut cuts = [0.0, 1.0, 0.0, 1.0, 0.0, 1.0];
        let (dx, dy) = (to.x - from.x, to.y - from.y);
        cuts[2] = (-from.y / dy).clamp(0.0, 1.0);
        cuts[3] = ((height - from.y) / dy).clamp(0.0, 1.0);
        if dx != 0.0 {
            cuts[4] = (-from.x / dx).clamp(0.0, 1.0);
            cuts[5] = ((width - from.x) / dx).clamp(0.0, 1.0);
        }
        cuts.sort_by(f32::total_cmp);
        let at = |t: f32| point(from.x + dx * t, from.y + dy * t);
        for pair in cuts.windows(2) {
            if pair[1] <= pair[0] {
                continue;
            }
            let middle = at((pair[0] + pair[1]) / 2.0).y;
            if middle < 0.0 || middle > height {
                continue;
            }
            let press = |p: Point| point(p.x.clamp(0.0, width), p.y.clamp(0.0, height));
            self.line(press(at(pair[0])), press(at(pair[1])));
        }
    }

    /// An edge within the box: the signed area it sweeps in each cell.
    fn line(&mut self, from: Point, to: Point) {
        if (from.y - to.y).abs() < 1.0e-9 {
            return;
        }
        let (direction, top, bottom) = if from.y < to.y {
            (1.0, from, to)
        } else {
            (-1.0, to, from)
        };
        let slope = (bottom.x - top.x) / (bottom.y - top.y);
        let width = self.width as f32;
        let mut x = top.x;
        let first = top.y as usize;
        let last = (bottom.y.ceil() as usize).min(self.height);
        for row in first..last {
            let tall = ((row + 1) as f32).min(bottom.y) - (row as f32).max(top.y);
            let next = (x + slope * tall).clamp(0.0, width);
            let swept = tall * direction;
            let (left, right) = if x < next { (x, next) } else { (next, x) };
            let floor = left.floor();
            let start = floor as usize;
            let ceil = right.ceil();
            let end = ceil as usize;
            let cells = &mut self.cells[row * self.stride..(row + 1) * self.stride];
            if end <= start + 1 {
                // Within one column.
                let middle = 0.5 * (x + next) - floor;
                cells[start] += swept - swept * middle;
                cells[start + 1] += swept * middle;
            } else {
                let per = 1.0 / (right - left);
                let into = left - floor;
                let head = 0.5 * per * (1.0 - into) * (1.0 - into);
                let tail = right - ceil + 1.0;
                let last_part = 0.5 * per * tail * tail;
                cells[start] += swept * head;
                if end == start + 2 {
                    cells[start + 1] += swept * (1.0 - head - last_part);
                } else {
                    let second = per * (1.5 - into);
                    cells[start + 1] += swept * (second - head);
                    for cell in &mut cells[start + 2..end - 1] {
                        *cell += swept * per;
                    }
                    let so_far = second + (end - start - 3) as f32 * per;
                    cells[end - 1] += swept * (1.0 - so_far - last_part);
                }
                cells[end] += swept * last_part;
            }
            x = next;
        }
    }
}

/// The color of a brush at each pixel.
enum Shader<'a> {
    Solid([f32; 4]),
    Gradient {
        gradient: &'a Gradient,
        /// From pixels to the gradient's own space.
        back: Matrix,
        colors: Vec<[f32; 4]>,
    },
}

fn premultiplied(color: Color, opacity: f32) -> [f32; 4] {
    let alpha = f32::from(color.a) / 255.0 * opacity;
    let part = |c: u8| f32::from(c) / 255.0 * alpha;
    [part(color.r), part(color.g), part(color.b), alpha]
}

impl<'a> Shader<'a> {
    fn new(brush: &'a Brush, matrix: Matrix) -> Self {
        match brush {
            Brush::Color(color) => Self::Solid(premultiplied(*color, 1.0)),
            Brush::Gradient(gradient, opacity) => {
                let Some(back) = matrix.then_within(gradient.to_shape).inverse() else {
                    return Self::Solid([0.0; 4]);
                };
                let stops = &gradient.stops;
                let colors = (0..256)
                    .map(|i| {
                        let t = i as f32 / 255.0;
                        let next = stops.iter().position(|s| s.0 >= t);
                        let (from, to) = match next {
                            Some(0) => (stops[0], stops[0]),
                            Some(i) => (stops[i - 1], stops[i]),
                            None => (stops[stops.len() - 1], stops[stops.len() - 1]),
                        };
                        let part = if to.0 > from.0 {
                            (t - from.0) / (to.0 - from.0)
                        } else {
                            0.0
                        };
                        let a = premultiplied(from.1, *opacity);
                        let b = premultiplied(to.1, *opacity);
                        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * part)
                    })
                    .collect();
                Self::Gradient {
                    gradient,
                    back,
                    colors,
                }
            }
        }
    }

    fn at(&self, pixel: Point) -> [f32; 4] {
        match self {
            Self::Solid(color) => *color,
            Self::Gradient {
                gradient,
                back,
                colors,
            } => {
                let p = back.apply(pixel);
                let t = match gradient.line {
                    Line::Linear(from, to) => {
                        let (dx, dy) = (to.x - from.x, to.y - from.y);
                        let length = dx * dx + dy * dy;
                        if length > 0.0 {
                            ((p.x - from.x) * dx + (p.y - from.y) * dy) / length
                        } else {
                            1.0
                        }
                    }
                    Line::Radial(center, radius) => {
                        if radius > 0.0 {
                            (p.x - center.x).hypot(p.y - center.y) / radius
                        } else {
                            1.0
                        }
                    }
                };
                let t = match gradient.spread {
                    Spread::Pad => t,
                    Spread::Repeat => t.rem_euclid(1.0),
                    Spread::Reflect => 1.0 - (t.rem_euclid(2.0) - 1.0).abs(),
                };
                // A value that is not a number lands on the first color.
                colors[(t.clamp(0.0, 1.0) * 255.0 + 0.5) as usize]
            }
        }
    }
}

/// Curves cut into straight lines that stay within `tolerance` of them.
fn flatten(path: &[Segment], tolerance: f32) -> Vec<Polyline> {
    let mut out: Vec<Polyline> = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    let mut start = Point::default();
    let mut total = 0;
    let finish = |out: &mut Vec<Polyline>, current: &mut Vec<Point>, closed: bool| {
        if current.len() > 1 {
            out.push((std::mem::take(current), closed));
        } else {
            current.clear();
        }
    };
    for segment in path {
        if total + current.len() >= MAX_POINTS {
            break;
        }
        // Drawing after a close begins again from where the shape began.
        if current.is_empty() && !matches!(segment, Segment::Move(_) | Segment::Close) {
            current.push(start);
        }
        match *segment {
            Segment::Move(p) => {
                total += current.len();
                finish(&mut out, &mut current, false);
                start = p;
                current.push(p);
            }
            Segment::Line(p) => current.push(p),
            Segment::Cubic(a, b, c) => {
                let from = current.last().copied().unwrap_or(start);
                cubic(&mut current, [from, a, b, c], tolerance, 0);
            }
            Segment::Close => {
                total += current.len();
                finish(&mut out, &mut current, true);
            }
        }
    }
    finish(&mut out, &mut current, false);
    out
}

fn cubic(out: &mut Vec<Point>, [a, b, c, d]: [Point; 4], tolerance: f32, depth: u32) {
    // How far the control points are from where a straight line has them.
    let off =
        |p: Point, t: f32| (p.x - (a.x + (d.x - a.x) * t)).hypot(p.y - (a.y + (d.y - a.y) * t));
    let flat = off(b, 1.0 / 3.0).max(off(c, 2.0 / 3.0)) <= tolerance;
    if flat || depth >= 10 || out.len() >= MAX_POINTS {
        out.push(d);
        return;
    }
    let half = |p: Point, q: Point| point((p.x + q.x) / 2.0, (p.y + q.y) / 2.0);
    let (ab, bc, cd) = (half(a, b), half(b, c), half(c, d));
    let (abc, bcd) = (half(ab, bc), half(bc, cd));
    let middle = half(abc, bcd);
    cubic(out, [a, ab, abc, middle], tolerance, depth + 1);
    cubic(out, [middle, bcd, cd, d], tolerance, depth + 1);
}

/// Cuts lines into the dashes of a pattern.
fn dashed(lines: &[Polyline], pattern: &[f32], offset: f32) -> Vec<Polyline> {
    let around: f32 = pattern.iter().sum();
    if !(around > 0.0 && around.is_finite()) {
        return lines.to_vec();
    }
    let mut out = Vec::new();
    for (points, closed) in lines {
        // Where in the pattern the line begins.
        let mut index = 0;
        let mut left = offset.rem_euclid(around);
        while left >= pattern[index] && pattern[index] < around {
            left -= pattern[index];
            index = (index + 1) % pattern.len();
        }
        let mut left = pattern[index] - left;
        let mut current = Vec::new();
        let ends = points.len() - usize::from(!*closed);
        for i in 0..ends {
            let (mut from, to) = (points[i], points[(i + 1) % points.len()]);
            let mut length = (to.x - from.x).hypot(to.y - from.y);
            while out.len() < MAX_PIECES {
                let drawing = index % 2 == 0;
                if drawing && current.is_empty() {
                    current.push(from);
                }
                if length <= left {
                    left -= length;
                    if drawing {
                        current.push(to);
                    }
                    break;
                }
                let t = left / length;
                from = point(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
                length -= left;
                if drawing {
                    current.push(from);
                    out.push((std::mem::take(&mut current), false));
                }
                index = (index + 1) % pattern.len();
                left = pattern[index];
            }
        }
        if current.len() > 1 {
            out.push((current, false));
        }
    }
    out
}

/// The polygons that together cover a stroke. All wind the same way, so that
/// where they overlap stays filled once.
fn outline(lines: &[Polyline], stroke: &Stroke, tolerance: f32) -> Vec<Vec<Point>> {
    let dashes;
    let lines = if stroke.dashes.is_empty() {
        lines
    } else {
        dashes = dashed(lines, &stroke.dashes, stroke.dash_offset);
        &dashes
    };
    let half = stroke.width / 2.0;
    let mut out: Vec<Vec<Point>> = Vec::new();
    let mut add = |mut polygon: Vec<Point>| {
        let area: f32 = (0..polygon.len())
            .map(|i| {
                let (a, b) = (polygon[i], polygon[(i + 1) % polygon.len()]);
                a.x * b.y - b.x * a.y
            })
            .sum();
        if area < 0.0 {
            polygon.reverse();
        }
        out.push(polygon);
    };
    // Steps around a circle that stay within tolerance of it.
    let steps = |turn: f32| {
        let each = 2.0 * (1.0 - tolerance / half).clamp(-1.0, 1.0).acos();
        (turn / each.max(0.05)).ceil().clamp(1.0, 64.0) as u32
    };
    let fan = |center: Point, from: f32, turn: f32| {
        let count = steps(turn.abs());
        let mut points = vec![center];
        points.extend((0..=count).map(|i| {
            let (sin, cos) = (from + turn * i as f32 / count as f32).sin_cos();
            point(center.x + cos * half, center.y + sin * half)
        }));
        points
    };

    for (points, closed) in lines {
        // Repeated points have no direction.
        let mut points: Vec<Point> = points.clone();
        points.dedup_by(|a, b| (a.x - b.x).abs() < 1.0e-6 && (a.y - b.y).abs() < 1.0e-6);
        if *closed && points.len() > 1 && points.first() == points.last() {
            points.pop();
        }
        if points.len() < 2 {
            // A line of no length still shows a round or square end.
            if let Some(&p) = points.first() {
                match stroke.cap {
                    LineCap::Butt => {}
                    LineCap::Round => add(fan(p, 0.0, std::f32::consts::TAU)),
                    LineCap::Square => add(vec![
                        point(p.x - half, p.y - half),
                        point(p.x + half, p.y - half),
                        point(p.x + half, p.y + half),
                        point(p.x - half, p.y + half),
                    ]),
                }
            }
            continue;
        }
        let closed = *closed && points.len() > 2;
        let count = points.len() - usize::from(!closed);
        let direction = |i: usize| {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            let length = (b.x - a.x).hypot(b.y - a.y);
            point((b.x - a.x) / length, (b.y - a.y) / length)
        };
        for i in 0..count {
            let (mut a, mut b) = (points[i], points[(i + 1) % points.len()]);
            let along = direction(i);
            if !closed && stroke.cap == LineCap::Square {
                if i == 0 {
                    a = point(a.x - along.x * half, a.y - along.y * half);
                }
                if i + 1 == count {
                    b = point(b.x + along.x * half, b.y + along.y * half);
                }
            }
            let (nx, ny) = (-along.y * half, along.x * half);
            add(vec![
                point(a.x + nx, a.y + ny),
                point(b.x + nx, b.y + ny),
                point(b.x - nx, b.y - ny),
                point(a.x - nx, a.y - ny),
            ]);
        }
        // Fill the notch on the outside of each turn.
        let joins = if closed {
            0..points.len()
        } else {
            1..points.len() - 1
        };
        for i in joins {
            let before = direction((i + points.len() - 1) % points.len());
            let after = direction(i);
            let turn = before.x * after.y - before.y * after.x;
            if turn.abs() < 1.0e-6 && before.x * after.x + before.y * after.y > 0.0 {
                continue;
            }
            let side = if turn > 0.0 { -half } else { half };
            let v = points[i];
            let first = point(v.x - before.y * side, v.y + before.x * side);
            let second = point(v.x - after.y * side, v.y + after.x * side);
            match stroke.join {
                LineJoin::Round => {
                    let from = (first.y - v.y).atan2(first.x - v.x);
                    let to = (second.y - v.y).atan2(second.x - v.x);
                    let mut sweep = to - from;
                    while sweep > std::f32::consts::PI {
                        sweep -= std::f32::consts::TAU;
                    }
                    while sweep < -std::f32::consts::PI {
                        sweep += std::f32::consts::TAU;
                    }
                    add(fan(v, from, sweep));
                }
                LineJoin::Miter => {
                    // How far the corner reaches, in half widths.
                    let dot = before.x * after.x + before.y * after.y;
                    let reach = (2.0 / (1.0 + dot).max(1.0e-6)).sqrt();
                    if reach <= stroke.miter_limit {
                        let middle = point(
                            first.x + second.x - 2.0 * v.x,
                            first.y + second.y - 2.0 * v.y,
                        );
                        let length = middle.x.hypot(middle.y).max(1.0e-6);
                        let far = reach * half / length;
                        add(vec![
                            v,
                            first,
                            point(v.x + middle.x * far, v.y + middle.y * far),
                            second,
                        ]);
                    } else {
                        add(vec![v, first, second]);
                    }
                }
                LineJoin::Bevel => add(vec![v, first, second]),
            }
        }
        if !closed && stroke.cap == LineCap::Round {
            for (end, along) in [
                (points[0], direction(0)),
                (points[points.len() - 1], {
                    let d = direction(count - 1);
                    point(-d.x, -d.y)
                }),
            ] {
                // The half turn behind the end.
                let from = along.y.atan2(along.x) + std::f32::consts::FRAC_PI_2;
                add(fan(end, from, std::f32::consts::PI));
            }
        }
    }
    out
}
