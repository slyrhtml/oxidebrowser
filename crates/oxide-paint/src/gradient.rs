//! Turns a gradient into a strip of colors and the way it lies across a tile.

use oxide_style::{Color, Direction, Extent, Gradient, GradientShape, Length, Stop};

/// Colors in a strip. A hard edge between two colors is blurred by no more
/// than one of these.
pub(crate) const RAMP_WIDTH: u32 = 1024;

/// Where a strip of colors lies, for a [`DisplayItem::Image`] that is one.
///
/// A point's position along the gradient is found from its distance to
/// `origin`, times `per_pixel`: the two parts added for a line, or taken
/// together as a length for circles. The strip then covers the positions from
/// `start` over `1 / scale`.
///
/// [`DisplayItem::Image`]: crate::DisplayItem::Image
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ramp {
    pub radial: bool,
    /// Measured from the top left of the tile.
    pub origin: [f32; 2],
    pub per_pixel: [f32; 2],
    pub start: f32,
    pub scale: f32,
    /// Whether the strip repeats, or its end colors carry on.
    pub repeating: bool,
}

/// The start of a line and its direction, and how long it is.
fn line(direction: Direction, width: f32, height: f32) -> ([f32; 2], [f32; 2], f32) {
    let (x, y) = match direction {
        Direction::Angle(angle) => (angle.sin(), -angle.cos()),
        // Toward a corner, the middle color runs between the other two.
        Direction::Toward(x, y) if x != 0.0 && y != 0.0 => (x * height, y * width),
        Direction::Toward(x, y) => (x, y),
    };
    let size = x.hypot(y);
    let (x, y) = if size > 0.0 {
        (x / size, y / size)
    } else {
        (0.0, 1.0)
    };
    let length = (x.abs() * width + y.abs() * height).max(0.001);
    let origin = [
        width / 2.0 - x * length / 2.0,
        height / 2.0 - y * length / 2.0,
    ];
    (origin, [x, y], length)
}

/// The radii of the circle or ellipse where a radial gradient ends.
fn radii(circle: bool, extent: Extent, at: [f32; 2], width: f32, height: f32) -> [f32; 2] {
    let across = [at[0].abs(), (width - at[0]).abs()];
    let down = [at[1].abs(), (height - at[1]).abs()];
    let closest = [across[0].min(across[1]), down[0].min(down[1])];
    let farthest = [across[0].max(across[1]), down[0].max(down[1])];
    let radii = match extent {
        Extent::ClosestSide if circle => [closest[0].min(closest[1]); 2],
        Extent::FarthestSide if circle => [farthest[0].max(farthest[1]); 2],
        Extent::ClosestSide => closest,
        Extent::FarthestSide => farthest,
        Extent::ClosestCorner if circle => [closest[0].hypot(closest[1]); 2],
        Extent::FarthestCorner if circle => [farthest[0].hypot(farthest[1]); 2],
        // An ellipse through the corner, shaped like the one to the sides.
        Extent::ClosestCorner => closest.map(|r| r * std::f32::consts::SQRT_2),
        Extent::FarthestCorner => farthest.map(|r| r * std::f32::consts::SQRT_2),
        Extent::Given([x, y]) => [
            x.resolve(width),
            if circle {
                x.resolve(width)
            } else {
                y.resolve(height)
            },
        ],
    };
    radii.map(|r| r.max(0.001))
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    // Mixed by how much each covers, so that fading to transparent does not
    // pass through a dark shade.
    let alpha = f32::from(a.a) * (1.0 - t) + f32::from(b.a) * t;
    let channel = |x: u8, y: u8| {
        let value = if alpha > 0.0 {
            (f32::from(x) * f32::from(a.a) * (1.0 - t) + f32::from(y) * f32::from(b.a) * t) / alpha
        } else {
            f32::from(x) * (1.0 - t) + f32::from(y) * t
        };
        value.round().clamp(0.0, 255.0) as u8
    };
    Color {
        r: channel(a.r, b.r),
        g: channel(a.g, b.g),
        b: channel(a.b, b.b),
        a: alpha.round().clamp(0.0, 255.0) as u8,
    }
}

/// Every color with its position, the line being `length` long.
fn places(stops: &[Stop], length: f32) -> Vec<(f32, Color)> {
    let along = |l: Length| l.resolve(length) / length;
    let mut at: Vec<Option<f32>> = stops
        .iter()
        .map(|stop| match *stop {
            Stop::Color(_, at) => at.map(along),
            Stop::Hint(at) => Some(along(at)),
        })
        .collect();
    let last = at.len().saturating_sub(1);
    if let Some(first) = at.first_mut() {
        first.get_or_insert(0.0);
    }
    if let Some(end) = at.last_mut() {
        end.get_or_insert(1.0);
    }
    // None may come before an earlier one.
    let mut most = f32::MIN;
    for place in at.iter_mut().flatten() {
        most = most.max(*place);
        *place = most;
    }
    // Those not said are spread evenly between their neighbors.
    let mut from = 0;
    for i in 1..=last {
        let (Some(end), Some(start)) = (at[i], at[from]) else {
            continue;
        };
        let step = (end - start) / (i - from) as f32;
        for (n, place) in at[from + 1..i].iter_mut().enumerate() {
            *place = Some(start + step * (n + 1) as f32);
        }
        from = i;
    }
    stops
        .iter()
        .zip(at)
        .enumerate()
        .filter_map(|(i, (stop, at))| {
            let color = match *stop {
                Stop::Color(color, _) => color,
                Stop::Hint(_) => match (stops.get(i.wrapping_sub(1)), stops.get(i + 1)) {
                    (Some(&Stop::Color(a, _)), Some(&Stop::Color(b, _))) => mix(a, b, 0.5),
                    _ => return None,
                },
            };
            Some((at.unwrap_or(0.0), color))
        })
        .collect()
}

fn color_at(places: &[(f32, Color)], t: f32) -> Color {
    let next = places.partition_point(|p| p.0 <= t);
    match (places.get(next.wrapping_sub(1)), places.get(next)) {
        (Some(&(from, a)), Some(&(to, b))) => mix(a, b, (t - from) / (to - from)),
        (Some(&(_, color)), None) | (None, Some(&(_, color))) => color,
        (None, None) => Color::TRANSPARENT,
    }
}

/// How a gradient lies across a tile of this size, and the pixels of its strip.
pub(crate) fn ramp(gradient: &Gradient, width: f32, height: f32) -> (Ramp, Vec<u8>) {
    let (radial, origin, per_pixel, length) = match gradient.shape {
        GradientShape::Linear(direction) => {
            let (origin, [x, y], length) = line(direction, width, height);
            (false, origin, [x / length, y / length], length)
        }
        GradientShape::Radial {
            circle,
            extent,
            center,
        } => {
            let at = [center[0].resolve(width), center[1].resolve(height)];
            let [x, y] = radii(circle, extent, at, width, height);
            (true, at, [1.0 / x, 1.0 / y], x)
        }
    };
    let mut places = places(&gradient.stops, length);
    let first = places.first().map_or(0.0, |p| p.0);
    let last = places.last().map_or(1.0, |p| p.0);
    let mut repeating = gradient.repeating;
    let (start, end) = if !repeating {
        (first.min(0.0), last.max(1.0))
    } else if last - first > 0.001 {
        (first, last)
    } else {
        // Too short to repeat: the last color alone.
        repeating = false;
        places.drain(..places.len().saturating_sub(1));
        (0.0, 1.0)
    };
    let pixels = (0..RAMP_WIDTH)
        .flat_map(|i| {
            let t = start + (i as f32 + 0.5) / RAMP_WIDTH as f32 * (end - start);
            let color = color_at(&places, t);
            [color.r, color.g, color.b, color.a]
        })
        .collect();
    let ramp = Ramp {
        radial,
        origin,
        per_pixel,
        start,
        scale: 1.0 / (end - start),
        repeating,
    };
    (ramp, pixels)
}
